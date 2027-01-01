//! Against `fake-mail`, a pretend `osascript` with a pretend Mail behind it.
#![cfg(unix)]

use std::path::PathBuf;

use friday_testkit::pretend_mail;

use super::*;

struct World {
    _dir: tempfile::TempDir,
    file: PathBuf,
    reader: Arc<dyn Reader>,
}

fn letter(id: i64, date: &str, from: &str, subject: &str, text: &str) -> Value {
    json!({
        "id": id, "date": format!("{date}T09:00:00"), "from": from, "subject": subject, "text": text, "is_read": true,
    })
}

/// Two folders of the chosen account, and another account that must never be read.
fn school() -> Value {
    let mut unread = letter(
        3,
        "2027-01-03",
        "Ana Díaz <ana@upr.example>",
        "Beca",
        "La matrícula cierra el viernes.",
    );
    unread["is_read"] = json!(false);
    json!({ "open": true, "accounts": [
        { "id": "home", "name": "Secret Name", "kind": "other", "folders": [
            { "name": "INBOX", "mail": [letter(9, "2027-01-09", "x", "Private matrícula", "never")] }] },
        { "id": "school", "name": "School", "kind": "unknown", "folders": [
            { "name": "Inbox", "mail": [unread, letter(1, "2026-10-01", "Registrar", "Old", "nothing here")] },
            { "name": "Classes: 2026/Fall", "mail": [
                letter(4, "2027-01-04", "Prof", "Your code is 482913", "Use it to sign in"),
                letter(2, "2026-12-02", "Prof", "Matricula form", "see\n\nthe   form https://a.example/go?token=abc"),
            ]}]},
    ]})
}

impl World {
    fn new(mail: &Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (program, file) = pretend_mail(dir.path(), mail);
        let settings = MailAppSettings {
            test_program: Some(program.to_string_lossy().into_owned()),
        };
        Self {
            file,
            reader: reader(credential(&settings, Some("school")).unwrap()).unwrap(),
            _dir: dir,
        }
    }

    fn set(&self, field: &str, value: Value) {
        let mut state: Value = serde_json::from_str(&std::fs::read_to_string(&self.file).unwrap()).unwrap();
        state[field] = value;
        std::fs::write(&self.file, state.to_string()).unwrap();
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.file.with_extension("json.log")).unwrap()
    }

    async fn find(&self, mut search: Value) -> Value {
        search["most"] = search["most"].as_u64().unwrap_or(10).into();
        self.reader.call(FIND_MAIL, &search).await.unwrap()
    }

    async fn ids(&self, search: Value) -> Vec<String> {
        let found = self.find(search).await;
        let mail = found["mail"].as_array().unwrap().iter();
        mail.map(|email| email["id"].as_str().unwrap().split(':').next().unwrap().to_string())
            .collect()
    }
}

#[tokio::test]
async fn it_finds_mail_in_every_folder_of_the_chosen_account_and_no_other() {
    let world = World::new(&school());
    assert_eq!(world.ids(json!({})).await, ["4", "3", "2", "1"]);
    assert_eq!(world.ids(json!({ "most": 2 })).await, ["4", "3"]);
    assert_eq!(world.ids(json!({ "unread": true })).await, ["3"]);
    assert_eq!(world.ids(json!({ "from": "ana diaz" })).await, ["3"]);
    assert_eq!(
        world.ids(json!({ "since": "2026-12-02", "until": "2027-01-03" })).await,
        ["3", "2"]
    );
    // In the text of one and the subject of another, whatever the accents.
    assert_eq!(world.ids(json!({ "words": ["matricula"] })).await, ["3", "2"]);
    assert_eq!(world.ids(json!({ "words": ["matrícula", "beca"] })).await, ["3"]);
    assert!(world.ids(json!({ "words": ["nowhere"] })).await.is_empty());
    for line in world.log().lines() {
        assert!(!line.contains("home") && !line.contains("matr"), "{line}");
    }
}

#[tokio::test]
async fn what_signs_in_never_leaves_the_server() {
    let world = World::new(&school());
    let found = world.find(json!({})).await;
    assert!(!found.to_string().contains("482913") && !found.to_string().contains("token=abc"));
    assert_eq!(found["mail"][0]["subject"], "(hidden)");
    assert_eq!(found["mail"][2]["text"], "see the form https://a.example/go…");
    let read = world
        .reader
        .call(READ_MAIL, &json!({ "id": "4:Classes: 2026/Fall" }))
        .await
        .unwrap();
    assert!(read["text"].as_str().unwrap().starts_with("(Hidden") && !read.to_string().contains("482913"));
    // The daemon hides it once more, and has to see it the same way.
    let item: MailItem = serde_json::from_value(read).unwrap();
    assert!(Email::new(item.received().unwrap()).is_hidden());
}

#[tokio::test]
async fn one_email_is_read_whole() {
    let world = World::new(&school());
    let read = world.reader.call(READ_MAIL, &json!({ "id": "3:Inbox" })).await.unwrap();
    assert!(
        read["text"]
            .as_str()
            .unwrap()
            .starts_with("La matrícula cierra el viernes.")
    );
    assert!(read["text"].as_str().unwrap().contains("has attachments"));
    assert_eq!((&read["unread"], &read["to"]), (&json!(true), &json!("me@example.com")));
    assert!(world.log().contains("read 49 school") || world.log().contains("read 50 school"));
    for (id, expected) in [
        ("8:Inbox", "isn't in Mail any more"),
        ("x", "that search_mail found"),
        ("9:INBOX", "isn't in"),
    ] {
        let err = world.reader.call(READ_MAIL, &json!({ "id": id })).await.unwrap_err();
        assert!(err.to_string().contains(expected), "{id}: {err}");
    }
}

#[tokio::test]
async fn a_closed_mail_is_opened_and_that_is_said() {
    let world = World::new(&school());
    world.set("open", json!(false));
    let found = world.find(json!({})).await;
    assert_eq!(
        (&found["just_opened"], found["mail"].as_array().unwrap().len()),
        (&json!(true), 4)
    );
    assert_eq!(world.log().lines().filter(|line| *line == "open").count(), 1);
    assert_eq!(world.find(json!({})).await["just_opened"], false);
}

#[tokio::test]
async fn what_is_wrong_is_said_without_mails_own_words() {
    let world = World::new(&school());
    world.set("refuses", json!(true));
    for tool in [IMPORT, FIND_MAIL, READ_MAIL, MAIL_ACCOUNTS] {
        let err = world.reader.call(tool, &json!({ "id": "3:Inbox", "most": 1 })).await;
        let err = format!("{:#}", err.unwrap_err());
        assert!(err.contains("Privacy & Security → Automation"), "{tool}: {err}");
        assert!(!err.contains("Secret"), "{err}");
    }
    world.set("refuses", json!(false));
    assert_eq!(world.reader.call(IMPORT, &json!({})).await.unwrap()["tasks"], json!([]));
    world.set("accounts", json!([]));
    let err = world.reader.call(IMPORT, &json!({})).await.unwrap_err().to_string();
    assert!(err.contains("isn't in Mail any more, or is turned off"), "{err}");
}

#[tokio::test]
async fn a_mail_that_hangs_is_given_up_on() {
    let world = World::new(&school());
    world.set("hangs", json!(true));
    let program = world.file.with_file_name("pretend-osascript");
    let app = App::new(Some(program.to_string_lossy().into_owned()));
    let began = Instant::now();
    let err = app
        .ask_open::<Value>("check", &["school".into()], began + Duration::from_secs(1))
        .await;
    let err = err.unwrap_err().to_string();
    assert!(
        err.contains("didn't answer within 1 seconds") && err.contains("fridayd"),
        "{err}"
    );
    assert!(began.elapsed() < Duration::from_secs(8));
}

#[tokio::test]
async fn a_big_folder_is_only_looked_through_as_far_as_it_goes() {
    let mail: Vec<_> = (0..1200)
        .map(|n| letter(5000 - n, &format!("20{:02}-06-01", 27 - n / 100), "Prof", "Hello", ""))
        .collect();
    let folders = json!([{ "name": "Inbox", "mail": mail }]);
    let world = World::new(&json!({ "open": true, "accounts": [
        { "id": "school", "name": "School", "kind": "unknown", "folders": folders }] }));
    // The latest are surely among those that were looked at.
    assert_eq!(world.find(json!({})).await["stopped_early"], false);
    assert_eq!(
        world.find(json!({ "since": "2024-01-01", "from": "ana" })).await["stopped_early"],
        false
    );
    assert_eq!(
        world.find(json!({ "since": "2010-01-01", "from": "ana" })).await["stopped_early"],
        true
    );
    assert_eq!(world.find(json!({ "from": "ana" })).await["stopped_early"], true);
}
