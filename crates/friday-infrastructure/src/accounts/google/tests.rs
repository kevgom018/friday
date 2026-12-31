//! Against a pretend Google.

use friday_application::ports::SecretStore;
use friday_testkit::{Script, fake_services};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use super::*;
use crate::accounts::oauth::SavedSignIn;
use crate::accounts::serve::{FIND_MAIL, IMPORT, LOOK_FOR, READ_MAIL, Reader};
use crate::accounts::{FoundMailItem, Items, MailItem};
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
            json!({"token": "an-access-token", "calendar": addresses.calendar_tools, "mail": addresses.mail_tools});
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

/// An email with everything that Google sends of one.
fn letter(id: &str, thread: &str, at: &str, labels: &[&str]) -> Value {
    json!({
        "id": id, "threadId": thread, "date": at, "labelIds": labels,
        "subject": "Final exam", "snippet": "It&#39;s on Friday",
        "plaintextBody": "It's on Friday at 9.\nSalón 104\n", "sender": "ana@upr.edu", "toRecipients": ["me@example.com"],
        "addressDisplayNames": [{"displayName": "Ana  Díaz", "emailAddress": "ana@upr.edu"}],
        "attachments": [{"filename": "topics.pdf", "id": "x", "mimeType": "application/pdf"}],
        "viewUrl": format!("https://mail.google.com/mail/?authuser=me#all/{id}"),
    })
}

async fn find(world: &World, search: Value) -> FoundMailItem {
    serde_json::from_value(world.reader().call(FIND_MAIL, &search).await.unwrap()).unwrap()
}

fn ids(found: &FoundMailItem) -> Vec<&str> {
    found.mail.iter().map(|email| email.id.as_str()).collect()
}

/// Local, as the user says it.
fn local(text: &str) -> String {
    let at = text.parse::<chrono::NaiveDateTime>().unwrap();
    at.and_local_timezone(chrono::Local).unwrap().to_utc().to_rfc3339()
}

#[tokio::test]
async fn mail_is_found_and_read_as_text() {
    let world = World::new().await;
    world.script.letters().messages = vec![
        letter("18c1", "18c1", &local("2027-01-31T23:30:00"), &["INBOX", "UNREAD"]),
        letter("18c2", "18c2", &local("2027-02-01T00:30:00"), &["UNREAD"]),
        letter("18c3", "18c3", &local("2027-01-01T00:30:00"), &["UNREAD"]),
        letter("18c4", "18c4", &local("2026-12-31T23:30:00"), &["UNREAD"]),
        letter("18c5", "18c5", &local("2027-01-15T12:00:00"), &["INBOX"]),
        letter("18c6", "18c6", &local("2027-01-15T12:00:00"), &["UNREAD", "TRASH"]),
    ];
    let search = json!({
        "words": ["final", "exam"], "from": "Ana", "unread": true, "since": "2027-01-01", "until": "2027-01-31", "most": 5
    });
    let found = find(&world, search).await;
    // The user's days, wherever Google's begin.
    assert_eq!(ids(&found), ["18c1", "18c3"]);
    assert!(found.held_back.is_none() && !found.stopped_early);
    let first = &found.mail[0];
    assert_eq!(
        (first.from.as_str(), first.to.as_str()),
        ("Ana Díaz <ana@upr.edu>", "me@example.com")
    );
    assert_eq!((first.text.as_str(), first.unread), ("It's on Friday", true));
    let asked = world.script.google_requests().remove(0);
    let query = r#"\"final\" \"exam\" from:\"Ana\" is:unread after:2026/12/31 before:2027/02/02"#;
    assert!(asked.contains(query), "{asked}");

    let read = world.reader().call(READ_MAIL, &json!({"id": "18c1"})).await.unwrap();
    let read: MailItem = serde_json::from_value(read).unwrap();
    assert_eq!(
        read.text,
        "It's on Friday at 9.\nSalón 104\n\n(Attached, not read: topics.pdf)"
    );
    assert_eq!(
        read.link.as_deref(),
        Some("https://mail.google.com/mail/?authuser=me#all/18c1")
    );
    for bad in ["", "../../me/profile", "18c1?format=raw"] {
        let read = world.reader().call(READ_MAIL, &json!({"id": bad})).await;
        assert!(read.is_err(), "{bad}");
    }
    // Every request went to the address that can't change anything without the user.
    for request in world.script.google_requests() {
        assert!(request.starts_with("POST /google/gmailmcp/mcp/v1self "), "{request}");
    }
}

/// Google finds conversations, and shows five of their emails.
#[tokio::test]
async fn a_long_conversation_has_its_newest_emails_and_only_those_that_were_asked_for() {
    let world = World::new().await;
    let messages: Vec<_> = (1..=8)
        .map(|day| {
            let labels: &[&str] = if day == 8 { &["UNREAD"] } else { &[] };
            let mut message = letter(&format!("a{day}"), "a1", &format!("2027-01-0{day}T12:00:00Z"), labels);
            if day % 2 == 0 {
                message["sender"] = json!("me@example.com");
            }
            message
        })
        .collect();
    world.script.letters().messages = messages;
    let latest = find(&world, json!({"most": 3})).await;
    assert_eq!(ids(&latest), ["a8", "a7", "a6"]);
    let unread = find(&world, json!({"unread": true, "most": 3})).await;
    assert_eq!(ids(&unread), ["a8"]);
    let from_ana = find(&world, json!({"from": "ana", "most": 3})).await;
    assert_eq!(ids(&from_ana), ["a7", "a5", "a3"]);
    // With words, those that Google showed are enough.
    let before = world.script.google_requests().len();
    let words = find(&world, json!({"words": ["exam"], "most": 9})).await;
    assert_eq!(ids(&words), ["a5", "a4", "a3", "a2", "a1"]);
    assert_eq!(world.script.google_requests().len(), before + 1);
}

#[tokio::test]
async fn what_google_leaves_out_is_counted() {
    let world = World::new().await;
    {
        let mut letters = world.script.letters();
        for day in 1..=9 {
            let id = format!("a{day}");
            letters
                .messages
                .push(letter(&id, &id, &format!("2027-01-0{day}T12:00:00Z"), &[]));
        }
        // The first page has nothing else, and isn't the last.
        for (id, reason) in [("a9", "ENCRYPTED"), ("a8", "SUSPICIOUS_SENDER"), ("a5", "ENCRYPTED")] {
            letters.held_back.insert(id.into(), reason.into());
        }
    }
    let found = find(&world, json!({"most": 3})).await;
    assert_eq!(ids(&found), ["a7", "a6", "a4"]);
    let held_back = found.held_back.unwrap();
    assert_eq!(held_back.at_least, 3);
    assert_eq!(held_back.why, ["a suspicious sender", "encrypted"]);

    let read = world.reader().call(READ_MAIL, &json!({"id": "a9"})).await;
    let err = format!("{:#}", read.unwrap_err());
    assert!(err.contains("open it in Gmail") && !err.contains("secret"), "{err}");
    let read = world.reader().call(READ_MAIL, &json!({"id": "b1"})).await;
    let err = format!("{:#}", read.unwrap_err());
    assert!(err.contains("doesn't have that") && !err.contains("secret"), "{err}");

    // Too many to look through.
    {
        let mut letters = world.script.letters();
        letters.held_back.clear();
        letters.messages = (0..40)
            .map(|at| {
                let id = format!("b{at}");
                letter(&id, &id, &format!("2027-01-01T12:{at:02}:00Z"), &[])
            })
            .collect();
    }
    let found = find(&world, json!({"most": 25})).await;
    assert!(found.stopped_early && found.mail.len() == 16, "{}", found.mail.len());
}

#[tokio::test]
async fn problems_say_what_to_do_and_quote_nothing() {
    let refusal = |code: u16| json!({"error": {"code": code, "message": "a private detail"}});
    let result = |result: Value| json!({"jsonrpc": "2.0", "id": 1, "result": result});
    for (answer, expected) in [
        (refusal(401), "friday integrations connect google"),
        (refusal(403), "Gmail MCP API"),
        (refusal(403), "tick every box"),
        (refusal(429), "too often"),
        (refusal(503), "Gmail isn't working right now"),
        (
            result(json!({"structuredContent": {"threads": "a private detail"}})),
            "wasn't what Friday expected",
        ),
    ] {
        let world = World::new().await;
        world.script.google("/gmailmcp/mcp/v1self", answer);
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
    for address in [
        real.sign_in,
        real.token,
        real.revoke,
        real.calendar_tools,
        real.mail_tools,
    ] {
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
