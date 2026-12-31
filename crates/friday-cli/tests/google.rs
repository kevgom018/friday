//! What a person does in a week with Google connected, with the real `friday` and `fridayd`, and a
//! pretend Google.
#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use friday_testkit::{Daemon, Deleting, FRIDAY, text, tool};
use serde_json::json;

/// What `friday` prints for these arguments, with these lines typed.
async fn friday(daemon: &Daemon, args: &[&str], typed: &str) -> String {
    let mut command = daemon.command(Path::new(env!("CARGO_BIN_EXE_friday")));
    command.args(args).stdin(Stdio::piped());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let typed = typed.to_string();
    // On another thread, because the pretend services need this one.
    let output = tokio::task::spawn_blocking(move || {
        let mut process = command.spawn().unwrap();
        process.stdin.take().unwrap().write_all(typed.as_bytes()).unwrap();
        process.wait_with_output().unwrap()
    });
    let output = output.await.unwrap();
    let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
    if std::env::var_os("FRIDAY_SHOW").is_some() {
        println!("$ friday {}\n{text}", args.join(" "));
    }
    assert!(output.status.success(), "{args:?}: {text}");
    text
}

/// The first id that a list shows before this title.
fn id_of(list: &str, title: &str) -> String {
    let line = list
        .lines()
        .find(|line| line.contains(title))
        .unwrap_or_else(|| panic!("{title}: {list}"));
    let is_id = |word: &&str| word.len() == 8 && word.chars().all(|c| c.is_ascii_hexdigit());
    line.split_whitespace()
        .find(is_id)
        .unwrap_or_else(|| panic!("{line}"))
        .to_string()
}

#[tokio::test]
async fn a_week_with_google() {
    let daemon = Daemon::start().await;
    let day = |days: i64| (chrono::Local::now() + chrono::TimeDelta::days(days)).date_naive();
    let at = |days: i64, hour: u32| {
        let time = day(days).and_hms_opt(hour, 0, 0).unwrap();
        time.and_local_timezone(chrono::Local).unwrap().to_utc()
    };
    let token = json!({"access_token": "a-short-token", "token_type": "Bearer", "expires_in": 3599});
    daemon.script.google("/token", token);
    daemon.script.google("/revoke", json!({}));
    let club = "club@group.calendar.google.com";
    {
        let mut agenda = daemon.script.agenda();
        agenda
            .calendars
            .push(json!({"id": club, "summary": "Club", "accessRole": "reader"}));
        for (id, calendar, title) in [("m1", "me@example.com", "Reunión"), ("c1", club, "Ensayo")] {
            agenda.meet(json!({
                "id": id, "calendar": calendar, "summary": title,
                "start": {"dateTime": at(3, 9).to_rfc3339()}, "end": {"dateTime": at(3, 10).to_rfc3339()}
            }));
        }
        let mut letters = daemon.script.letters();
        letters.receive("1a", "Hola", "Nos vemos el lunes");
        letters.receive("2b", "Secreto", "from a stranger");
        letters.held_back.insert("2b".into(), "SUSPICIOUS_SENDER".into());
    }
    let mut client = daemon.connect().await;
    client
        .request(json!({"type": "connect_integration", "name": "google"}))
        .await;

    // Only the user's own calendar, until they choose.
    let schedule = friday(&daemon, &["schedule"], "").await;
    assert!(
        schedule.contains("Reunión") && !schedule.contains("Ensayo"),
        "{schedule}"
    );
    friday(&daemon, &["integrations", "calendars", "google", "--read", "Club"], "").await;
    assert!(friday(&daemon, &["schedule"], "").await.contains("Ensayo"));

    // A plan, copied to Google, and moved there.
    for title in ["Repasar", "Leer"] {
        let due = day(6).to_string();
        let task = json!({"type": "save_task", "title": title, "estimate_minutes": 60, "due": due});
        client.request(task).await;
    }
    let board = friday(&daemon, &["board"], "").await;
    let (first, second) = (id_of(&board, "Repasar"), id_of(&board, "Leer"));
    friday(&daemon, &["task", "place", &second, "--before", &first], "").await;
    let board = friday(&daemon, &["board"], "").await;
    assert!(board.find("Leer") < board.find("Repasar"), "{board}");
    let proposed = friday(&daemon, &["plan", "make"], "").await;
    let plan = proposed.split("friday plan approve ").nth(1).unwrap();
    let plan = plan.split_whitespace().next().unwrap();
    friday(&daemon, &["plan", "approve", plan], "").await;
    friday(&daemon, &["plan", "calendar", "on", "--saved"], "").await;
    assert_eq!(daemon.script.agenda().planned().len(), 2);
    {
        let mut agenda = daemon.script.agenda();
        let mut planned = agenda.planned();
        let event = planned.iter_mut().find(|event| event["summary"] == "Repasar").unwrap();
        let local = |hour| json!({"dateTime": at(4, hour).format("%Y-%m-%dT%H:%M:%S").to_string(), "timeZone": "UTC"});
        (event["start"], event["end"]) = (local(15), local(16));
        event["updated"] = json!(chrono::Utc::now().to_rfc3339());
    }
    friday(&daemon, &["integrations", "refresh", "google"], "").await;
    let plan = friday(&daemon, &["plan"], "").await;
    let moved = plan.lines().find(|line| line.contains("Repasar")).unwrap();
    assert!(moved.contains("15:00") || moved.contains("3:00"), "{plan}");

    // Taken back. One was moved by the user, so it stays; for the other, Google asks.
    daemon.script.agenda().deleting = Deleting::Asks;
    friday(&daemon, &["plan", "undo"], "").await;
    for _ in 0..200 {
        let plan = client.request(json!({"type": "get_plan"})).await;
        if plan["plan"]["calendar"]["asking"] == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    // Nobody is at a terminal, so typing a yes doesn't count.
    let asked = friday(&daemon, &["plan", "calendar", "clean-up"], "1\n").await;
    assert!(asked.contains("Leer") && asked.contains("Allow once"), "{asked}");
    assert_eq!(daemon.script.agenda().shown().len(), 4, "{asked}");
    // The app's way.
    let leftovers = client.request(json!({"type": "list_leftovers"})).await;
    let block = leftovers["items"][0]["block"].clone();
    let asked = client.request(json!({"type": "delete_leftover", "block": block})).await;
    let answer = json!({
        "type": "answer_leftover", "block": block, "question": asked["question"]["id"], "choice": "ALLOW_ONCE"
    });
    client.request(answer).await;
    let left = daemon
        .script
        .agenda()
        .planned()
        .iter()
        .filter(|event| event["status"] != "cancelled")
        .count();
    assert_eq!(left, 1, "the one that the user moved");

    // Mail, and what's missing from it.
    daemon.script.push([
        tool("search_mail", json!({"words": ""})),
        text("One, and Google held back another."),
    ]);
    friday(&daemon, &["ask", "any", "mail?"], "").await;
    let chats = client.request(json!({"type": "list_conversations"})).await.to_string();
    assert!(chats.contains("any mail?"), "{chats}");
    let audit = client.request(json!({"type": "list_audit"})).await["items"].to_string();
    assert!(
        audit.contains("1 emails, maybe not all") && !audit.contains("lunes"),
        "{audit}"
    );

    // Nothing of Google's stays, except the chat, which the user is told about.
    let gone = friday(&daemon, &["integrations", "disconnect", "google"], "y\n").await;
    assert!(gone.contains("any mail?"), "{gone}");
    let schedule = friday(&daemon, &["schedule"], "").await;
    assert!(
        !schedule.contains("Reunión") && !schedule.contains("Ensayo"),
        "{schedule}"
    );
    assert!(
        daemon
            .script
            .agenda()
            .events
            .iter()
            .any(|event| event["calendar"] != FRIDAY)
    );
    for private in ["Reunión", "Ensayo", "Repasar", "lunes", "a-short-token"] {
        assert!(!daemon.log().contains(private), "the log has `{private}`");
    }
}
