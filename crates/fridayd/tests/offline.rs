//! A real daemon whose line to the internet is cut, with a model on this computer
//! (docs/decisions/0049-a-local-model-without-internet.md).
#![cfg(unix)]

use friday_testkit::{Client, Daemon, Line, Scratch, stream, text, tool};
use serde_json::{Value, json};

async fn start() -> (Daemon, Line) {
    let (scratch, line) = Scratch::with_local_model().await;
    (Daemon::start_in(scratch).await, line)
}

async fn say(client: &mut Client, conversation: &Value, text: &str) {
    client
        .send(json!({"type": "chat", "text": text, "conversation": conversation}))
        .await;
}

/// Reads to the end of the turn. Returns what was announced, and the messages' types.
async fn listen(client: &mut Client) -> (Vec<Value>, Vec<String>) {
    let (mut announced, mut types) = (Vec::new(), Vec::new());
    loop {
        let message = client.next().await;
        let kind = message["type"].as_str().unwrap().to_string();
        types.push(kind.clone());
        match kind.as_str() {
            "stand_in" => announced.push(message),
            "done" | "error" => return (announced, types),
            _ => {}
        }
    }
}

fn providers(daemon: &Daemon) -> Vec<String> {
    let db = rusqlite::Connection::open(daemon.dir.path().join("friday.db")).unwrap();
    let mut rows = db
        .prepare("SELECT provider FROM messages WHERE provider IS NOT NULL ORDER BY rowid")
        .unwrap();
    rows.query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn tasks(daemon: &Daemon) -> i64 {
    let db = rusqlite::Connection::open(daemon.dir.path().join("friday.db")).unwrap();
    db.query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_local_model_answers_while_the_line_is_cut() {
    let (daemon, line) = start().await;
    let (mut client, mut watcher) = (daemon.connect().await, daemon.connect().await);
    watcher.request(json!({"type": "subscribe"})).await;
    daemon.script.push_title("Zebras");
    daemon.script.push([text("Hello.")]);
    say(&mut client, &Value::Null, "hi").await;
    let id = client.until("turn_started").await["conversation"].clone();
    assert!(listen(&mut client).await.0.is_empty());

    line.cut(true);
    daemon
        .script
        .push([tool("save_task", json!({"title": "Buy milk"})), text("Saved.")]);
    say(&mut client, &id, "remember the milk").await;
    let (announced, _) = listen(&mut client).await;
    let expected = json!([{"type": "stand_in", "model": "local-1", "instead_of": "fake-1"}]);
    assert_eq!(json!(announced), expected);
    let event = watcher.until("stand_in").await;
    assert_eq!((&event["conversation"], &event["model"]), (&id, &json!("local-1")));
    assert_eq!(tasks(&daemon), 1);

    let status = daemon.connect().await.request(json!({"type": "status"})).await;
    assert_eq!(
        (&status["state"], &status["model"]),
        (&json!("ready"), &json!("local-1"))
    );
    assert_eq!(
        (&status["provider"], &status["unreachable"]),
        (&json!("local"), &json!("fake-1"))
    );
    assert_eq!(providers(&daemon).first().unwrap(), "fake");
    assert_eq!(providers(&daemon).last().unwrap(), "local");
}

/// The line is cut after the usual model asked for a tool, and while the tool runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_that_ran_isnt_run_again_by_the_other_model() {
    let (scratch, line) = Scratch::with_local_model().await;
    scratch.integrate("letters", "good", false);
    let daemon = Daemon::start_in(scratch).await;
    let mut client = daemon.connect().await;
    client
        .request(json!({"type": "connect_integration", "name": "letters"}))
        .await;
    daemon.script.push([
        tool("save_task", json!({"title": "Buy milk"})),
        tool("letters__echo", json!({"text": "hi"})),
        text("All done."),
    ]);
    say(&mut client, &Value::Null, "remember the milk, and say hi").await;
    let asked = client.until("confirm_request").await;
    line.cut(true);
    client
        .send(json!({"type": "answer_approval", "approval": asked["approval"], "approve": true}))
        .await;
    let (announced, types) = listen(&mut client).await;
    assert_eq!((announced.len(), types.last().unwrap().as_str()), (1, "done"));
    assert_eq!(tasks(&daemon), 1);
    let chats: Vec<_> = daemon.script.asked().into_iter().take(3).collect();
    assert_eq!(chats, ["fake-1", "fake-1", "local-1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_was_half_shown_isnt_said_again() {
    let (daemon, line) = start().await;
    let mut client = daemon.connect().await;
    daemon.script.push([
        stream(&["It's ", "due ", "on ", "the ", "first ", "Monday "]),
        text("Monday."),
    ]);
    say(&mut client, &Value::Null, "when is it due?").await;
    let id = client.until("turn_started").await["conversation"].clone();
    client.until("text_delta").await;
    line.cut(true);
    let (announced, types) = listen(&mut client).await;
    assert_eq!((announced.len(), types.last().unwrap().as_str()), (0, "error"));

    say(&mut client, &id, "again, please").await;
    let (announced, types) = listen(&mut client).await;
    assert_eq!((announced.len(), types.last().unwrap().as_str()), (1, "done"));
}

/// The private one is out of reach as well, and the local one may have what's private: it's on this computer.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_chat_goes_on_with_the_local_model() {
    let (scratch, line) = Scratch::with_local_model().await;
    scratch.integrate("letters", "good", true);
    let daemon = Daemon::start_in(scratch).await;
    let mut client = daemon.connect().await;
    client
        .request(json!({"type": "connect_integration", "name": "letters"}))
        .await;
    daemon
        .script
        .push([tool("letters__echo", json!({"text": "code 123456"})), text("A code.")]);
    say(&mut client, &Value::Null, "anything in my mail?").await;
    let id = client.until("turn_started").await["conversation"].clone();
    client.until("done").await;
    line.cut(true);
    daemon.script.push([text("It was 123456.")]);
    say(&mut client, &id, "which code?").await;
    let (announced, _) = listen(&mut client).await;
    assert_eq!(announced[0]["instead_of"], "private-1");
    // What a turn says is kept under the one that answered last.
    assert_eq!(providers(&daemon), ["private", "private", "local"]);
}

/// Nobody waits for suggestions, so they wait for the usual model.
#[tokio::test(flavor = "multi_thread")]
async fn what_she_does_by_herself_waits_for_the_usual_model() {
    let (daemon, line) = start().await;
    let mut client = daemon.connect().await;
    line.cut(true);
    let token = json!({"access_token": "a-short-token", "token_type": "Bearer", "expires_in": 3599});
    daemon.script.google("/token", token);
    let at = |hours| (chrono::Local::now() + chrono::TimeDelta::days(6) + chrono::TimeDelta::hours(hours)).to_rfc3339();
    daemon.script.agenda().meet(json!({
        "id": "x1", "status": "confirmed", "summary": "Examen parcial",
        "start": {"dateTime": at(0)}, "end": {"dateTime": at(1)}
    }));
    client
        .request(json!({"type": "connect_integration", "name": "google"}))
        .await;
    let on = json!({"type": "update_settings", "planner": {"suggest": true}});
    client.request(on).await;
    for _ in 0..200 {
        let status = client.request(json!({"type": "status"})).await;
        if status["planning"].get("problem").is_some() {
            assert!(daemon.script.asked().is_empty());
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("nothing waited:\n{}", daemon.log());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_setting_or_the_local_server_she_says_so() {
    let (daemon, line) = start().await;
    let mut client = daemon.connect().await;
    line.cut(true);
    daemon.script.show(json!({"capabilities": ["completion"]}));
    say(&mut client, &Value::Null, "hi").await;
    let error = client.until("error").await["message"].as_str().unwrap().to_string();
    assert!(error.contains("`local-1` on this computer couldn't answer"), "{error}");
    assert!(error.contains("can't use tools"), "{error}");

    let off = json!({"type": "update_settings", "offline_provider": ""});
    let settings = client.request(off).await;
    assert!(settings["settings"].get("offline_provider").is_none());
    say(&mut client, &Value::Null, "hi").await;
    let error = client.until("error").await["message"].as_str().unwrap().to_string();
    assert!(error.contains("could not reach"), "{error}");

    let wrong = json!({"type": "update_settings", "offline_provider": "nowhere"});
    assert_eq!(client.request(wrong).await["type"], "error");
}
