//! Against a pretend Microsoft.

use chrono::TimeZone;
use friday_testkit::{Script, fake_services};
use serde_json::{Value, json};

use super::*;
use crate::accounts::serve::{FIND_MAIL, IMPORT, READ_MAIL};
use crate::accounts::{FoundMailItem, Items};
use crate::secrets::MemorySecrets;

struct World {
    script: Script,
    settings: OutlookSettings,
}

impl World {
    async fn new() -> Self {
        let script = Script::default();
        let port = fake_services(script.clone()).await;
        let settings = OutlookSettings {
            test_server: Some(format!("http://127.0.0.1:{port}/outlook")),
            ..Default::default()
        };
        Self { script, settings }
    }

    fn graph(&self) -> Arc<dyn Reader> {
        let access = oauth::Access {
            token: "an-access-token".into(),
            expires: chrono::Utc::now(),
            new_refresh_token: None,
        };
        reader(credential(&self.settings, &access).unwrap()).unwrap()
    }

    fn link(&self) -> Arc<dyn Reader> {
        let link = format!("{}/a-secret/calendar.ics", self.settings.test_server.as_ref().unwrap());
        reader(link_credential(&self.settings, &link).unwrap()).unwrap()
    }
}

async fn import(reader: &Arc<dyn Reader>) -> Result<Items> {
    let window = json!({"from": "2027-01-01", "to": "2027-06-30"});
    Ok(serde_json::from_value(reader.call(IMPORT, &window).await?)?)
}

const VIEW: &str = "/v1.0/me/calendar/calendarView";

#[tokio::test]
async fn graph_gives_the_calendar_page_by_page() {
    let world = World::new().await;
    let graph = Addresses::of(&world.settings).unwrap().graph;
    let when = |time: &str| json!({"dateTime": format!("{time}.0000000"), "timeZone": "UTC"});
    world.script.outlook(
        VIEW,
        json!({
            "@odata.nextLink": format!("{graph}/me/calendar/more?$skip=2"),
            "value": [
                {"id": "AAk-1=", "subject": "Reunión <CIIC>  4010", "bodyPreview": "Traer\r\nel borrador", "isAllDay": false,
                 "start": when("2027-01-15T13:00:00"), "end": when("2027-01-15T14:20:00"),
                 "location": {"displayName": "Oficina 210"}, "responseStatus": {"response": "accepted"},
                 "webLink": "https://outlook.office365.com/owa/?itemid=1"},
                {"id": "no", "subject": "Declined", "start": when("2027-01-15T13:00:00"), "end": when("2027-01-15T14:00:00"),
                 "responseStatus": {"response": "declined"}},
                {"id": "off", "subject": "Canceled", "isCancelled": true,
                 "start": when("2027-01-15T13:00:00"), "end": when("2027-01-15T14:00:00")},
            ],
        }),
    );
    world.script.outlook(
        "/v1.0/me/calendar/more",
        json!({"value": [{"id": "trip", "subject": null, "isAllDay": true, "location": null,
            "start": when("2027-03-01T00:00:00"), "end": when("2027-03-03T00:00:00"), "showAs": "free"}]}),
    );
    let items = import(&world.graph()).await.unwrap();
    assert!(items.events_complete);
    let [meeting, trip] = &items.events[..] else {
        panic!("{items:?}");
    };
    assert_eq!(
        (meeting.external_id.as_str(), meeting.title.as_str()),
        ("event:AAk-1=", "Reunión <CIIC> 4010")
    );
    assert_eq!(
        (trip.title.as_str(), trip.start.as_str(), trip.end.as_str()),
        ("(no title)", "2027-03-01", "2027-03-03")
    );
    let found = items.found().unwrap().events;
    assert_eq!(found.events[0].span.start().to_rfc3339(), "2027-01-15T13:00:00+00:00");
    assert_eq!(found.events[0].location.as_deref(), Some("Oficina 210"));

    let requests = world.script.outlook_requests();
    assert!(
        requests.iter().all(|request| request.starts_with("GET ")),
        "{requests:?}"
    );
    assert!(requests.iter().all(|request| !request.contains("an-access-token")));
}

#[tokio::test]
async fn the_token_only_goes_to_microsoft() {
    let world = World::new().await;
    for elsewhere in [
        "https://evil.example/v1.0/me",
        "http://127.0.0.1:1/outlook/v1.0.evil/me",
    ] {
        world
            .script
            .outlook(VIEW, json!({"value": [], "@odata.nextLink": elsewhere}));
        let err = import(&world.graph()).await.unwrap_err().to_string();
        assert!(err.contains("wasn't what Friday expected"), "{err}");
    }
    for bad in [
        "https://evil.example",
        "http://localhost.evil.example",
        "http://10.0.0.1",
    ] {
        let settings = OutlookSettings {
            test_server: Some(bad.into()),
            ..Default::default()
        };
        assert!(Addresses::of(&settings).is_err(), "{bad}");
    }
    for bad in ["", "upr.edu/../x", "a b", "x?y"] {
        let settings = OutlookSettings {
            tenant: bad.into(),
            ..Default::default()
        };
        assert!(Addresses::of(&settings).is_err(), "{bad}");
    }
    let real = Addresses::of(&OutlookSettings::default()).unwrap();
    assert!(
        real.sign_in
            .starts_with("https://login.microsoftonline.com/organizations/")
    );
    assert_eq!(real.graph, "https://graph.microsoft.com/v1.0");
}

fn message(id: &str, at: &str, read: bool) -> Value {
    json!({"id": id, "subject": "Examen final", "receivedDateTime": at, "isRead": read, "bodyPreview": "Es el viernes",
        "from": {"emailAddress": {"name": "Ana Díaz", "address": "ana@upr.edu"}},
        "toRecipients": [{"emailAddress": {"name": "me@upr.edu", "address": "me@upr.edu"}}],
        "webLink": "https://outlook.office365.com/owa/?ItemID=1"})
}

#[tokio::test]
async fn graph_finds_and_reads_mail() {
    let world = World::new().await;
    world.script.outlook(
        "/v1.0/me/messages",
        json!({"value": [
            message("AAk_1=", "2027-01-20T15:00:00Z", false),
            message("read", "2027-01-20T15:00:00Z", true),
            message("early", "2026-12-30T15:00:00Z", false),
        ]}),
    );
    let search = json!({
        "words": ["Examen", "OR"], "from": "Ana Díaz", "unread": true, "since": "2027-01-01", "until": "2027-01-31", "most": 5
    });
    let found = world.graph().call(FIND_MAIL, &search).await.unwrap();
    let found = serde_json::from_value::<FoundMailItem>(found).unwrap().mail;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        (found[0].from.as_str(), found[0].to.as_str()),
        ("Ana Díaz <ana@upr.edu>", "me@upr.edu")
    );
    assert_eq!((found[0].text.as_str(), found[0].unread), ("Es el viernes", true));
    let asked = world.script.outlook_requests().remove(0);
    assert!(
        asked.contains(
            "%24search=%22examen+AND+or+AND+from%3Aana+AND+from%3Ad%C3%ADaz+AND+received%3E%3D12%2F31%2F2026"
        ),
        "{asked}"
    );

    let latest = json!({"unread": true, "most": 3});
    world.graph().call(FIND_MAIL, &latest).await.unwrap();
    let asked = world.script.outlook_requests().remove(1);
    for part in ["isRead+eq+false", "%24orderby=receivedDateTime+desc", "%24top=3"] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    assert!(!asked.contains("search"), "{asked}");

    let mut whole = message("AAk_1=", "2027-01-20T15:00:00Z", false);
    whole["body"] = json!({"contentType": "text", "content": "Es el viernes a las 9.\r\nSalón 104\r\n"});
    whole["hasAttachments"] = json!(true);
    world.script.outlook("/v1.0/me/messages/AAk_1=", whole);
    let read = world.graph().call(READ_MAIL, &json!({"id": "AAk_1="})).await.unwrap();
    assert_eq!(
        read["text"],
        "Es el viernes a las 9.\r\nSalón 104\n\n(It has attachments, which weren't read.)"
    );
    for bad in ["", "../../me", "a/b", "a?$select=body", "a%2Fb"] {
        assert!(
            world.graph().call(READ_MAIL, &json!({"id": bad})).await.is_err(),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn problems_say_what_to_do_and_quote_nothing() {
    for (answer, expected) in [
        (json!({"error": {"code": 401}}), "friday integrations connect outlook"),
        (json!({"error": {"code": 403}}), "calendar link instead"),
        (json!({"error": {"code": 429}}), "too often"),
        (json!({"error": {"code": 503}}), "isn't working right now"),
        (
            json!({"error": {"code": "MailboxNotEnabledForRESTAPI", "message": "a private detail"}}),
            "no Outlook mailbox",
        ),
        (json!({"value": "a private detail"}), "wasn't what Friday expected"),
    ] {
        let world = World::new().await;
        world.script.outlook(VIEW, answer);
        let err = format!("{:#}", import(&world.graph()).await.unwrap_err());
        assert!(err.contains(expected), "{expected}: {err}");
        assert!(!err.contains("private"), "{err}");
    }
}

#[tokio::test]
async fn signing_in_needs_no_secret_and_explains_a_refusal() {
    let world = World::new().await;
    let token = "/organizations/oauth2/v2.0/token";
    let granted = json!({"access_token": "a", "token_type": "Bearer", "expires_in": 3599, "refresh_token": "keep-me",
        "scope": "https://graph.microsoft.com/Calendars.Read Mail.Read openid"});
    world.script.outlook(token, granted);
    let client = || OAuthClient::new("my-client", None).unwrap();
    for (answer, expected) in [
        ("code=the-code", None),
        ("error=access_denied", Some("calendar link instead")),
        ("error=consent_required", Some("an administrator has to approve it")),
    ] {
        let sign_in = super::sign_in(&world.settings, client()).await.unwrap();
        let address = url::Url::parse(sign_in.address()).unwrap();
        let fields: std::collections::HashMap<_, _> = address.query_pairs().into_owned().collect();
        assert_eq!(fields["scope"], "Calendars.Read Mail.Read offline_access");
        let back = url::Url::parse(&fields["redirect_uri"]).unwrap();
        assert_eq!((back.scheme(), back.host_str()), ("http", Some("localhost")));
        let waiting = tokio::spawn(sign_in.finish());
        let visit = format!(
            "http://127.0.0.1:{}/?{answer}&state={}",
            back.port().unwrap(),
            fields["state"]
        );
        reqwest::get(visit).await.unwrap();
        match (waiting.await.unwrap(), expected) {
            (Ok(saved), None) => assert_eq!(saved.refresh_token, "keep-me"),
            (Err(err), Some(expected)) => assert!(err.to_string().contains(expected), "{err}"),
            (Ok(_), Some(expected)) => panic!("should have said {expected}"),
            (Err(err), None) => panic!("{err}"),
        }
    }
    let asked = world.script.outlook_requests();
    assert!(asked[0].contains("code_verifier=") && !asked[0].contains("client_secret"));
}

#[test]
fn only_a_link_to_a_calendar_in_outlook_is_kept() {
    let settings = OutlookSettings::default();
    let secrets = MemorySecrets::default();
    let good = "https://outlook.office365.com/owa/calendar/a-secret@upr.edu/b/calendar.ics";
    for (bad, expected) in [
        ("", "isn't a link"),
        ("a-secret", "isn't a link"),
        ("https://evil.example/a-secret/calendar.ics", "isn't from Outlook"),
        (
            "http://outlook.office365.com/a-secret/calendar.ics",
            "isn't from Outlook",
        ),
        (
            "https://outlook.office365.com.evil.example/a-secret/calendar.ics",
            "isn't from Outlook",
        ),
        (
            "https://outlook.office365.com:8443/a-secret/calendar.ics",
            "isn't from Outlook",
        ),
        ("http://127.0.0.1:80/a-secret/calendar.ics", "isn't from Outlook"),
        ("https://outlook.office365.com/a-secret/calendar.html", "ends in .ics"),
    ] {
        let err = save_link(&settings, &secrets, bad).unwrap_err().to_string();
        assert!(err.contains(expected) && !err.contains("a-secret"), "{bad}: {err}");
    }
    assert_eq!(secrets.get("outlook").unwrap(), None);
    save_link(
        &settings,
        &secrets,
        &format!(" {} ", good.replace("https://", "webcal://")),
    )
    .unwrap();
    let saved = Saved::parse(&secrets.get("outlook").unwrap().unwrap()).unwrap();
    assert!(matches!(saved, Saved::Link { calendar_link } if calendar_link == good));
}

/// As Outlook writes them: zones with the names Windows gives them, and long lines cut.
const PUBLISHED: &str = "BEGIN:VCALENDAR\r
METHOD:PUBLISH\r
PRODID:Microsoft Exchange Server 2010\r
VERSION:2.0\r
X-WR-CALNAME:Calendar\r
BEGIN:VTIMEZONE\r
TZID:SA Western Standard Time\r
BEGIN:STANDARD\r
DTSTART:16010101T000000\r
TZOFFSETFROM:-0400\r
TZOFFSETTO:-0400\r
END:STANDARD\r
BEGIN:DAYLIGHT\r
DTSTART:16010101T000000\r
TZOFFSETFROM:-0400\r
TZOFFSETTO:-0400\r
END:DAYLIGHT\r
END:VTIMEZONE\r
BEGIN:VTIMEZONE\r
TZID:Eastern Standard Time\r
BEGIN:STANDARD\r
DTSTART:16010101T020000\r
TZOFFSETFROM:-0400\r
TZOFFSETTO:-0500\r
RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=1SU;BYMONTH=11\r
END:STANDARD\r
BEGIN:DAYLIGHT\r
DTSTART:16010101T020000\r
TZOFFSETFROM:-0500\r
TZOFFSETTO:-0400\r
RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=2SU;BYMONTH=3\r
END:DAYLIGHT\r
END:VTIMEZONE\r
BEGIN:VEVENT\r
DESCRIPTION:Traer el borrador\\, impreso\\nSalón al fondo\r
UID:meeting\r
SUMMARY:Reunión con la profe\r
 sora\r
DTSTART;TZID=SA Western Standard Time:20270115T090000\r
DTEND;TZID=SA Western Standard Time:20270115T100000\r
LOCATION:Oficina 210\r
STATUS:CONFIRMED\r
BEGIN:VALARM\r
ACTION:DISPLAY\r
DESCRIPTION:Reminder\r
TRIGGER:-PT15M\r
END:VALARM\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:class\r
SUMMARY:Clase\r
RRULE:FREQ=WEEKLY;UNTIL=20270324T140000Z;INTERVAL=1;BYDAY=MO,WE;WKST=SU\r
EXDATE;TZID=Eastern Standard Time:20270308T100000,20270310T100000\r
DTSTART;TZID=\"Eastern Standard Time\":20270301T100000\r
DTEND;TZID=\"Eastern Standard Time\":20270301T112000\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:class\r
RECURRENCE-ID;TZID=Eastern Standard Time:20270317T100000\r
SUMMARY:Clase (movida)\r
DTSTART;TZID=Eastern Standard Time:20270318T150000\r
DTEND;TZID=Eastern Standard Time:20270318T162000\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:holiday\r
SUMMARY:Receso\r
DTSTART;VALUE=DATE:20270322\r
DTEND;VALUE=DATE:20270327\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:off\r
SUMMARY:Canceled\r
STATUS:CANCELLED\r
DTSTART:20270115T130000Z\r
DTEND:20270115T140000Z\r
END:VEVENT\r
BEGIN:VEVENT\r
UID:old\r
SUMMARY:Last year\r
DTSTART:20260115T130000Z\r
DURATION:PT1H\r
END:VEVENT\r
END:VCALENDAR\r
";

#[tokio::test]
async fn a_published_calendar_is_read_with_its_repeating_events() {
    let world = World::new().await;
    world.script.outlook("/a-secret/calendar.ics", json!(PUBLISHED));
    let items = import(&world.link()).await.unwrap();
    assert!(items.events_complete);
    let of = |id: &str| -> Vec<_> {
        let all = items.events.iter().filter(|event| event.external_id.starts_with(id));
        let mut all: Vec<_> = all
            .map(|event| (event.start.clone(), event.title.as_str(), event.external_id.as_str()))
            .collect();
        all.sort();
        all
    };
    let meeting = items
        .events
        .iter()
        .find(|event| event.external_id == "event:meeting")
        .unwrap();
    assert_eq!(meeting.title, "Reunión con la profesora");
    assert_eq!(
        (meeting.start.as_str(), meeting.end.as_str()),
        ("2027-01-15T13:00:00+00:00", "2027-01-15T14:00:00+00:00")
    );
    assert_eq!(
        meeting.description.as_deref(),
        Some("Traer el borrador, impreso\nSalón al fondo")
    );

    // Its clocks change on March 14; two were skipped, one was moved, and the last one ends it.
    let class: Vec<_> = of("event:class");
    let expected = [
        ("2027-03-01T15:00:00+00:00", "Clase", "event:class:20270301T150000Z"),
        ("2027-03-03T15:00:00+00:00", "Clase", "event:class:20270303T150000Z"),
        ("2027-03-15T14:00:00+00:00", "Clase", "event:class:20270315T140000Z"),
        (
            "2027-03-18T19:00:00+00:00",
            "Clase (movida)",
            "event:class:20270317T140000Z",
        ),
        ("2027-03-22T14:00:00+00:00", "Clase", "event:class:20270322T140000Z"),
        ("2027-03-24T14:00:00+00:00", "Clase", "event:class:20270324T140000Z"),
    ];
    let expected: Vec<_> = expected
        .iter()
        .map(|(at, title, id)| (at.to_string(), *title, *id))
        .collect();
    assert_eq!(class, expected);
    let holiday = items
        .events
        .iter()
        .find(|event| event.external_id == "event:holiday")
        .unwrap();
    assert!(holiday.all_day);
    assert_eq!(
        (holiday.start.as_str(), holiday.end.as_str()),
        ("2027-03-22", "2027-03-27")
    );
    assert_eq!(items.events.len(), 8, "the cancelled one and the old one aren't there");
    assert_eq!(items.found().unwrap().events.events.len(), 8);
}

fn one_event(lines: &str) -> String {
    format!("BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:x\nSUMMARY:X\n{lines}\nEND:VEVENT\nEND:VCALENDAR\n")
}

#[tokio::test]
async fn repeating_events_follow_their_rule() {
    let world = World::new().await;
    for (lines, count, first, complete) in [
        ("DTSTART;VALUE=DATE:20200115\nRRULE:FREQ=YEARLY", 1, "2027-01-15", true),
        (
            "DTSTART;VALUE=DATE:20270115\nRRULE:FREQ=DAILY;UNTIL=20270117",
            3,
            "2027-01-15",
            true,
        ),
        (
            "DTSTART:20261231T120000Z\nDURATION:PT30M\nRRULE:FREQ=DAILY;COUNT=5",
            4,
            "2027-01-01T12:00:00+00:00",
            true,
        ),
        (
            "DTSTART:20270131T120000Z\nRRULE:FREQ=MONTHLY;BYDAY=-1FR;COUNT=2",
            2,
            "2027-02-26T12:00:00+00:00",
            true,
        ),
        // What isn't understood leaves the rest alone, and nothing is taken for removed.
        ("DTSTART:20270115T120000Z\nRRULE:FREQ=SOMETIMES", 0, "", false),
        ("DTSTART:20270115T120000Z\nRRULE:FREQ=DÍA", 0, "", false),
        ("DTSTART:soon", 0, "", false),
        (
            "DTSTART:20270101T120000Z\nRRULE:FREQ=MINUTELY",
            1000,
            "2027-01-01T12:00:00+00:00",
            false,
        ),
    ] {
        world.script.outlook("/a-secret/calendar.ics", json!(one_event(lines)));
        let items = import(&world.link()).await.unwrap();
        assert_eq!(
            (items.events.len(), items.events_complete),
            (count, complete),
            "{lines}"
        );
        let start = items.events.first().map_or("", |event| event.start.as_str());
        assert_eq!(start, first, "{lines}");
    }
}

#[tokio::test]
async fn a_link_that_stopped_working_or_broke_off_says_so() {
    let whole = one_event("DTSTART:20270115T120000Z");
    let half = whole.trim_end().trim_end_matches("END:VCALENDAR").to_string();
    for (answer, expected) in [
        (json!({"error": {"code": 404}}), "publish it again"),
        (json!({"error": {"code": 503}}), "isn't working right now"),
        (json!(half), "wasn't a calendar"),
        (json!("<html>Sign in</html>"), "wasn't a calendar"),
    ] {
        let world = World::new().await;
        world.script.outlook("/a-secret/calendar.ics", answer);
        let err = format!("{:#}", import(&world.link()).await.unwrap_err());
        assert!(err.contains(expected) && !err.contains("a-secret"), "{expected}: {err}");
    }
}

#[test]
fn a_file_says_which_events_are_free() {
    let free = |lines: &str| {
        let file = one_event(&format!("DTSTART:20270115T130000Z\nDTEND:20270115T140000Z\n{lines}"));
        let day = |day| chrono::Utc.with_ymd_and_hms(2027, 1, day, 0, 0, 0).unwrap();
        super::file::read(&file, day(1)..day(31)).unwrap().events[0].free
    };
    assert!(!free("STATUS:CONFIRMED"));
    assert!(free("TRANSP:TRANSPARENT"));
    assert!(free("X-MICROSOFT-CDO-BUSYSTATUS:FREE"));
    assert!(free("TRANSP:OPAQUE\nX-MICROSOFT-CDO-BUSYSTATUS:WORKINGELSEWHERE"));
    assert!(!free("TRANSP:TRANSPARENT\nX-MICROSOFT-CDO-BUSYSTATUS:TENTATIVE"));
}
