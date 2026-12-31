//! Against a pretend Google.

use friday_application::ports::SecretStore;
use friday_testkit::{Script, fake_services};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use super::*;
use crate::accounts::oauth::SavedSignIn;
use crate::accounts::serve::{FIND_MAIL, IMPORT, LOOK_FOR, READ_MAIL, Reader};
use crate::accounts::{Items, MailItem};
use crate::secrets::MemorySecrets;

struct World {
    script: Script,
    settings: GoogleSettings,
}

impl World {
    async fn new() -> Self {
        let script = Script::default();
        let port = fake_services(script.clone()).await;
        let settings = GoogleSettings {
            test_server: Some(format!("http://127.0.0.1:{port}/google")),
            ..Default::default()
        };
        Self { script, settings }
    }

    fn reader(&self) -> GoogleReader {
        let addresses = Addresses::of(&self.settings).unwrap();
        let credential =
            json!({"token": "an-access-token", "calendar": addresses.calendar_tools, "mail": addresses.mail});
        GoogleReader::new(credential).unwrap()
    }

    async fn import(&self) -> Result<Items> {
        self.import_from(Value::Null).await
    }

    async fn import_from(&self, calendars: Value) -> Result<Items> {
        let window = json!({"from": "2027-01-01", "to": "2027-06-30", "calendars": calendars});
        Ok(serde_json::from_value(self.reader().call(IMPORT, &window).await?)?)
    }
}

/// A calendar as Google knows it: what it's called doesn't matter.
fn calendar(id: &str, role: &str) -> Value {
    json!({"id": id, "summary": format!("{id}'s"), "accessRole": role})
}

#[tokio::test]
async fn events_come_as_the_user_sees_them_with_the_calendars_they_can_choose() {
    let world = World::new().await;
    {
        let mut agenda = world.script.agenda();
        agenda.calendars = vec![
            calendar("family@group.calendar.google.com", "writer"),
            calendar("boss@example.com", "freeBusyReader"),
            calendar("me@example.com", "owner"),
        ];
        for event in [
            json!({"id": "a_20270115T130000Z", "recurringEventId": "a", "summary": "Class <MATE>  3031",
             "description": "<b>Bring</b> a calculator", "location": "Room 104", "htmlLink": "https://www.google.com/calendar/event?eid=1",
             "start": {"dateTime": "2027-01-15T09:00:00-04:00", "timeZone": "America/Puerto_Rico"}, "end": {"dateTime": "2027-01-15T10:20:00-04:00"}}),
            json!({"id": "trip", "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-03"}, "availability": "AVAILABILITY_FREE"}),
            json!({"id": "no", "summary": "Declined", "attendees": [{"self": true, "responseStatus": "declined"}],
             "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-02"}}),
            json!({"id": "home", "summary": "Home", "eventType": "WORKING_LOCATION",
             "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-02"}}),
            json!({"id": "ana", "summary": "Ana's birthday", "eventType": "BIRTHDAY",
             "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-02"}}),
            json!({"id": "old", "summary": "Too long ago", "start": {"date": "2026-03-01"}, "end": {"date": "2026-03-02"}}),
            json!({"id": "secret", "calendar": "boss@example.com", "summary": "Hidden", "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-02"}}),
        ] {
            agenda.meet(event);
        }
        // The same event, seen from another calendar.
        agenda.events.push(
            json!({"id": "trip", "calendar": "family@group.calendar.google.com", "summary": "Other",
            "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-03"}}),
        );
    }
    let items = world.import().await.unwrap();
    assert!(items.events_complete);
    let calendars = items.calendars.clone().unwrap();
    let shown: Vec<_> = calendars
        .iter()
        .map(|one| (one.id.as_str(), one.main, one.busy_only))
        .collect();
    assert_eq!(
        shown,
        [
            ("boss@example.com", false, Some(true)),
            ("me@example.com", true, Some(false)),
            ("family@group.calendar.google.com", false, Some(false)),
        ]
    );
    assert_eq!(calendars[1].name, "me@example.com's");
    let [class, birthday, trip, again] = &items.events[..] else {
        panic!("{items:?}");
    };
    assert_eq!(class.title, "Class <MATE> 3031");
    assert_eq!((class.free, trip.free, birthday.free), (false, true, true));
    assert_eq!(class.description.as_deref(), Some("Bring a calculator"));
    assert_eq!((trip.title.as_str(), trip.all_day), ("(no title)", true));
    assert_eq!(
        trip.external_id, again.external_id,
        "the user's own calendar comes first"
    );

    let found = items.found().unwrap().events;
    assert!(found.complete);
    assert_eq!(found.events[0].external_id, "event:a_20270115T130000Z");
    assert_eq!(found.events[0].span.start().to_rfc3339(), "2027-01-15T13:00:00+00:00");
    let begins = |event: &friday_domain::schedule::ImportedEvent| {
        event
            .span
            .start()
            .with_timezone(&chrono::Local)
            .naive_local()
            .to_string()
    };
    assert_eq!(begins(&found.events[2]), "2027-03-01 00:00:00");
    for request in world.script.google_requests() {
        assert!(request.starts_with("POST /google/calendarmcp/mcp/v1self "), "{request}");
        assert!(!request.contains("an-access-token"));
    }

    // Only the chosen ones are read, and the others are still listed.
    let before = world.script.google_requests().len();
    let one = json!(["family@group.calendar.google.com"]);
    let items = world.import_from(one).await.unwrap();
    assert_eq!(items.events.len(), 1);
    assert_eq!(items.calendars.unwrap()[0].busy_only, None);
    assert_eq!(world.script.google_requests().len(), before + 2);
}

#[tokio::test]
async fn an_answer_that_would_make_events_look_gone_is_not_believed() {
    let world = World::new().await;
    let whole = json!({"id": "a", "summary": "Class", "recurrence": ["RRULE:FREQ=WEEKLY"],
        "start": {"date": "2027-03-01"}, "end": {"date": "2027-03-02"}});
    world.script.agenda().meet(whole);
    let err = world.import().await.unwrap_err().to_string();
    assert!(err.contains("without its dates") && !err.contains("Class"), "{err}");

    world.script.agenda().calendars.clear();
    let err = world.import().await.unwrap_err().to_string();
    assert!(err.contains("didn't list any calendars"), "{err}");
}

#[tokio::test]
async fn what_is_missing_is_looked_for_before_it_counts_as_gone() {
    let world = World::new().await;
    let event = |id: &str, more: Value| {
        let mut event = json!({"id": id, "summary": "Private title",
            "start": {"dateTime": "2028-01-15T09:00:00Z"}, "end": {"dateTime": "2028-01-15T10:00:00Z"}});
        event.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        event
    };
    {
        let mut agenda = world.script.agenda();
        agenda.meet(event("later", json!({})));
        agenda.meet(event("off", json!({"status": "cancelled"})));
        agenda.meet(event("theirs", json!({})));
        agenda.meet(event("series", json!({"recurrence": ["RRULE:FREQ=WEEKLY"]})));
        agenda.held_back.extend(["theirs".into(), "class".into()]);
    }
    let me = "me@example.com";
    let ids = [
        ("later", None),
        ("off", Some(me)),
        ("theirs", Some(me)),
        ("nowhere", None),
        ("series_20270115T130000Z", Some(me)),
        ("class_20270115T130000Z", Some(me)),
        ("class_20270122T130000Z", Some(me)),
        ("class_20270129", Some(me)),
    ];
    let missing = ids.map(|(id, calendar)| json!({"external_id": format!("event:{id}"), "calendar": calendar}));
    let ask = json!({"events": missing, "calendars": [me, "shared@group.calendar.google.com"]});
    let answers = world.reader().call(LOOK_FOR, &ask).await.unwrap();
    assert_eq!(answers[0]["there"]["external_id"], "event:later");
    assert_eq!(answers[0]["there"]["calendar"], me);
    let rest: Vec<_> = answers.as_array().unwrap()[1..]
        .iter()
        .map(|one| one.as_str().unwrap())
        .collect();
    assert_eq!(
        rest,
        [
            "gone",
            "held_back",
            "gone",
            "gone",
            "held_back",
            "held_back",
            "held_back"
        ]
    );
    // Two for the one that's in neither calendar, and one for the whole class.
    assert_eq!(world.script.google_requests().len(), 7);

    // It couldn't say.
    world.script.agenda().broken = Some("get_event".into());
    let answers = world.reader().call(LOOK_FOR, &ask).await.unwrap();
    assert!(
        answers.as_array().unwrap().iter().all(|one| one == "unknown"),
        "{answers}"
    );
}

fn coded(text: &str) -> String {
    // Written the slow way: only the decoder is Friday's.
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bits: Vec<u8> = text
        .bytes()
        .flat_map(|byte| (0..8).rev().map(move |at| byte >> at & 1))
        .collect();
    let letter = |six: &[u8]| {
        let value = (0..6).fold(0, |value, at| value << 1 | six.get(at).copied().unwrap_or(0));
        char::from(LETTERS[usize::from(value)])
    };
    bits.chunks(6).map(letter).collect()
}

#[tokio::test]
async fn mail_is_found_and_read_as_text() {
    let world = World::new().await;
    world.script.google(
        "/gmail/v1/users/me/messages",
        json!({"messages": [{"id": "18c1"}, {"id": "gone"}]}),
    );
    world
        .script
        .google("/gmail/v1/users/me/messages/gone", json!({"error": {"code": 404}}));
    world.script.google(
        "/gmail/v1/users/me/messages/18c1",
        json!({
            "id": "18c1", "labelIds": ["INBOX", "UNREAD"], "snippet": "It&#39;s on Friday", "internalDate": "1799000000000",
            "payload": {
                "mimeType": "multipart/mixed",
                "headers": [{"name": "from", "value": "Ana Díaz <ana@upr.edu>"}, {"name": "Subject", "value": "Final exam"}],
                "parts": [
                    {"mimeType": "multipart/alternative", "parts": [
                        {"mimeType": "text/plain", "body": {"data": coded("It's on Friday at 9.\nSalón 104")}},
                        {"mimeType": "text/html", "body": {"data": coded("<p>It's on <b>Friday</b></p>")}},
                    ]},
                    {"mimeType": "application/pdf", "filename": "topics.pdf", "body": {"attachmentId": "x"}},
                ],
            },
        }),
    );
    let search = json!({
        "words": ["final", "OR"], "from": "ana", "unread": true, "since": "2027-01-01", "until": "2027-01-31", "most": 5
    });
    let found: Vec<MailItem> = serde_json::from_value(world.reader().call(FIND_MAIL, &search).await.unwrap()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].from, "Ana Díaz <ana@upr.edu>");
    assert_eq!((found[0].text.as_str(), found[0].unread), ("It's on Friday", true));
    let asked = world.script.google_requests().remove(0);
    assert!(
        asked.contains("q=%22final%22+%22OR%22+from%3A%22ana%22+is%3Aunread+after%3A"),
        "{asked}"
    );
    assert!(asked.contains("maxResults=5"), "{asked}");

    let read = world.reader().call(READ_MAIL, &json!({"id": "18c1"})).await.unwrap();
    let read: MailItem = serde_json::from_value(read).unwrap();
    assert_eq!(
        read.text,
        "It's on Friday at 9.\nSalón 104\n\n(Attached, not read: topics.pdf)"
    );
    for bad in ["", "../../me/profile", "18c1?format=raw"] {
        assert!(
            world.reader().call(READ_MAIL, &json!({"id": bad})).await.is_err(),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn problems_say_what_to_do_and_quote_nothing() {
    let refusal = |code: u16, reason: &str| json!({"error": {"code": code, "message": "a private detail", "errors": [{"reason": reason}]}});
    let mail = "/gmail/v1/users/me/messages";
    for (answer, expected) in [
        (refusal(401, "authError"), "friday integrations connect google"),
        (refusal(403, "accessNotConfigured"), "Gmail API"),
        (refusal(403, "insufficientPermissions"), "tick every box"),
        (refusal(403, "rateLimitExceeded"), "too often"),
        (refusal(503, "backendError"), "isn't working right now"),
        (json!({"messages": "a private detail"}), "wasn't what Friday expected"),
    ] {
        let world = World::new().await;
        world.script.google(mail, answer);
        let search = json!({"words": [], "unread": false, "most": 5});
        let err = format!("{:#}", world.reader().call(FIND_MAIL, &search).await.unwrap_err());
        assert!(err.contains(expected), "{expected}: {err}");
        assert!(!err.contains("private"), "{err}");
    }

    let world = World::new().await;
    world.script.agenda().broken = Some("list_calendars".into());
    let err = format!("{:#}", world.import().await.unwrap_err());
    assert!(
        err.contains("Google Calendar isn't working right now") && !err.contains("private"),
        "{err}"
    );
    world.script.agenda().refuse_sign_in = true;
    let err = format!("{:#}", world.import().await.unwrap_err());
    assert!(err.contains("friday integrations connect google"), "{err}");
}

#[test]
fn only_a_test_can_send_the_sign_in_elsewhere() {
    for bad in [
        "https://evil.example",
        "http://localhost.evil.example",
        "http://10.0.0.1/google",
        "x",
    ] {
        let settings = GoogleSettings {
            test_server: Some(bad.into()),
            ..Default::default()
        };
        assert!(Addresses::of(&settings).is_err(), "{bad}");
    }
    let real = Addresses::of(&GoogleSettings::default()).unwrap();
    for address in [real.sign_in, real.token, real.revoke, real.calendar_tools, real.mail] {
        assert!(
            address.starts_with("https://") && address.contains("google"),
            "{address}"
        );
    }
}

/// What a browser does with the answer. Returns the page it shows.
async fn visit(address: &str) -> String {
    let url = Url::parse(address).unwrap();
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", url.port().unwrap()))
        .await
        .unwrap();
    let path = &url[url::Position::BeforePath..];
    let request = format!("GET {path} HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut page = String::new();
    stream.read_to_string(&mut page).await.unwrap();
    page
}

fn field(address: &str, name: &str) -> String {
    let url = Url::parse(address).unwrap();
    let found = url.query_pairs().find(|(known, _)| known == name);
    found.unwrap_or_else(|| panic!("no {name} in {address}")).1.into_owned()
}

fn client() -> OAuthClient {
    OAuthClient::new(" my-client ", Some("my-secret")).unwrap()
}

#[tokio::test]
async fn signing_in_goes_through_the_browser_and_back() {
    let world = World::new().await;
    let granted = json!({"access_token": "a", "token_type": "Bearer", "expires_in": 3599, "refresh_token": "keep-me", "scope": SCOPES.join(" ")});
    world.script.google("/token", granted);
    let sign_in = super::sign_in(&world.settings, client()).await.unwrap();
    let address = sign_in.address().to_string();
    assert_eq!(field(&address, "client_id"), "my-client");
    assert_eq!(field(&address, "code_challenge_method"), "S256");
    assert_eq!(field(&address, "access_type"), "offline");
    assert_eq!(field(&address, "scope"), SCOPES.join(" "));
    assert!(!address.contains("my-secret"));
    let back = field(&address, "redirect_uri");
    let state = field(&address, "state");

    let waiting = tokio::spawn(sign_in.finish());
    // Someone else's answer, and what browsers ask for by themselves, change nothing.
    let _unused = tokio::net::TcpStream::connect(back.trim_start_matches("http://"))
        .await
        .unwrap();
    for other in ["/favicon.ico", "/?code=theirs&state=guess", "/?error=access_denied"] {
        assert!(visit(&format!("{back}{other}")).await.starts_with("HTTP/1.1 404"));
    }
    let page = visit(&format!("{back}/?state={state}&code=the-code")).await;
    assert!(page.contains("You can close this page") && !page.contains("the-code"));
    let saved = waiting.await.unwrap().unwrap();
    assert_eq!(saved.refresh_token, "keep-me");

    let asked = world.script.google_requests();
    assert_eq!(asked.len(), 1);
    for part in [
        "code=the-code",
        "code_verifier=",
        "client_secret=my-secret",
        "grant_type=authorization_code",
    ] {
        assert!(asked[0].contains(part), "{part}: {}", asked[0]);
    }

    let secrets = MemorySecrets::default();
    saved.save(&secrets, Account::Google).unwrap();
    saved.client.save(&secrets, Account::Google).unwrap();
    let kept = SavedSignIn::parse(&secrets.get("google").unwrap().unwrap(), Account::Google).unwrap();
    assert_eq!(kept.refresh_token, "keep-me");
    assert_eq!(OAuthClient::saved(&secrets, Account::Google).unwrap().id, "my-client");
}

#[tokio::test]
async fn a_sign_in_that_is_refused_or_incomplete_says_so() {
    let half = json!({"access_token": "a", "token_type": "Bearer", "refresh_token": "r", "scope": SCOPES[0]});
    for (visits, token, expected) in [
        ("error=access_denied", json!({}), "you didn't allow it"),
        ("error=other", json!({}), "refused the sign-in"),
        ("code=x", half, "tick every box"),
        (
            "code=x",
            json!({"error": "invalid_client", "error_description": "private"}),
            "doesn't know that client",
        ),
    ] {
        let world = World::new().await;
        world.script.google("/token", token);
        let sign_in = super::sign_in(&world.settings, client()).await.unwrap();
        let (back, state) = (
            field(sign_in.address(), "redirect_uri"),
            field(sign_in.address(), "state"),
        );
        let waiting = tokio::spawn(sign_in.finish());
        visit(&format!("{back}/?{visits}&state={state}")).await;
        let err = format!("{:#}", waiting.await.unwrap().err().unwrap());
        assert!(err.contains(expected) && !err.contains("private"), "{expected}: {err}");
    }
}

#[tokio::test]
async fn a_refresh_token_that_ended_says_to_sign_in_again() {
    let world = World::new().await;
    let saved = SavedSignIn {
        client: client(),
        refresh_token: "old".into(),
    };
    let service = service(&world.settings).unwrap();
    world.script.google("/token", json!({"error": "invalid_grant"}));
    let err = oauth::access(&service, &saved).await.err().unwrap().to_string();
    assert!(err.contains("friday integrations connect google"), "{err}");

    world.script.google(
        "/token",
        json!({"access_token": "a", "token_type": "Bearer", "expires_in": 60, "refresh_token": "new"}),
    );
    let access = oauth::access(&service, &saved).await.unwrap();
    assert_eq!(
        (access.token.as_str(), access.new_refresh_token.as_deref()),
        ("a", Some("new"))
    );
}
