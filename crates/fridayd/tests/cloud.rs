//! The cloud copy with real daemons, and a real Postgres in Docker. Without Docker these tests end at
//! once, except where `FRIDAY_NEEDS_DOCKER` is set, as in CI.
#![cfg(unix)]

use std::path::Path;
use std::time::Duration;

use friday_infrastructure::cloud::script;
use friday_testkit::{COPY_PASSWORD, Daemon, PASSPHRASE, Scratch, Supabase, text};
use serde_json::{Value, json};

async fn supabase() -> Option<Supabase> {
    Supabase::start(&script(COPY_PASSWORD).unwrap()).await
}

async fn start(supabase: &Supabase) -> Daemon {
    let mut scratch = Scratch::new().await;
    scratch.use_supabase(supabase);
    Daemon::start_in(scratch).await
}

async fn cloud(daemon: &Daemon, message: Value) -> Value {
    daemon.connect().await.request(message).await["cloud"].clone()
}

/// Waits until the copy is as it should be.
async fn until(daemon: &Daemon, what: &str, is_so: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    for _ in 0..600 {
        last = cloud(daemon, json!({"type": "get_cloud"})).await;
        if is_so(&last) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "not {what}: {last}\n{}",
        daemon.log().lines().rev().take(30).collect::<Vec<_>>().join("\n")
    );
}

async fn until_up_to_date(daemon: &Daemon) -> Value {
    until(daemon, "up to date", |cloud| {
        cloud["is_whole"] == true && cloud["waiting"] == 0 && cloud.get("problem").is_none()
    })
    .await
}

async fn add_task(daemon: &Daemon, title: &str) {
    let task = json!({"type": "save_task", "title": title});
    assert_eq!(daemon.connect().await.request(task).await["type"], "task");
}

fn tasks_in(folder: &Path) -> i64 {
    let db = rusqlite::Connection::open(folder.join("friday.db")).unwrap();
    db.query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))
        .unwrap()
}

/// How many tasks arrived, which only somebody with the key can tell apart from the rest.
fn sent(daemon: &Daemon, kind: &str) -> i64 {
    let db = rusqlite::Connection::open(daemon.dir.path().join("friday.db")).unwrap();
    db.query_row("SELECT count(*) FROM cloud_sent WHERE kind = ?1", [kind], |row| {
        row.get(0)
    })
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn what_happens_arrives_by_itself_and_nothing_secret_is_logged() {
    let Some(supabase) = supabase().await else { return };
    let daemon = start(&supabase).await;
    let mut watcher = daemon.connect().await;
    watcher.request(json!({"type": "subscribe"})).await;
    add_task(&daemon, "Read about zebras").await;
    let on = cloud(&daemon, json!({"type": "turn_on_cloud"})).await;
    assert_eq!((&on["state"], &on["is_whole"]), (&json!("on"), &json!(false)));
    until_up_to_date(&daemon).await;
    let event = async { while watcher.next().await["event"]["kind"] != "cloud_updated" {} };
    tokio::time::timeout(Duration::from_secs(10), event).await.unwrap();

    daemon.script.push([text("Zebras have stripes.")]);
    daemon
        .connect()
        .await
        .send(json!({"type": "chat", "text": "zebras?"}))
        .await;
    // The title is given in the background, so wait for the messages themselves.
    for _ in 0..200 {
        if sent(&daemon, "messages") >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    until_up_to_date(&daemon).await;
    assert!(sent(&daemon, "messages") >= 2);
    let dump = supabase.dump().to_lowercase();
    assert!(!dump.contains("zebra") && !dump.contains("7a65627261"));

    let log = daemon.log();
    for secret in [COPY_PASSWORD, PASSPHRASE, "postgresql://"] {
        assert!(!log.contains(secret), "{secret} is in the log");
    }
    let status = daemon.connect().await.request(json!({"type": "status"})).await;
    assert_eq!(status["cloud"]["state"], "on");
}

/// Kills her again and again while she sends, and looks at what arrived.
#[tokio::test(flavor = "multi_thread")]
async fn killing_her_while_she_sends_loses_and_repeats_nothing() {
    let Some(supabase) = supabase().await else { return };
    let mut daemon = start(&supabase).await;
    {
        let db = rusqlite::Connection::open(daemon.dir.path().join("friday.db")).unwrap();
        let sql = "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
             INSERT INTO conversations (id, title, source, created_at, updated_at)
             SELECT 'c' || i, hex(randomblob(900)), 'cli', '', '' FROM n";
        db.execute_batch(sql).unwrap();
    }
    cloud(&daemon, json!({"type": "turn_on_cloud"})).await;
    for round in 0..5 {
        // Around the moment that she begins to send, which is some seconds after starting.
        tokio::time::sleep(Duration::from_millis(5_000 + round * 170)).await;
        add_task(&daemon, &format!("Task {round}")).await;
        daemon.restart().await;
    }
    until_up_to_date(&daemon).await;
    assert_eq!(tasks_in(daemon.dir.path()), 5);
    let all =
        supabase.sql("select count(*), count(distinct name), (select count(*) from friday.copies) from friday.records");
    // The chats, the tasks, the planning row and the settings.
    assert_eq!(all, format!("{0}|{0}|1", 3000 + 5 + 1 + 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_line_she_works_the_same_and_sends_later() {
    let Some(supabase) = supabase().await else { return };
    let daemon = start(&supabase).await;
    cloud(&daemon, json!({"type": "turn_on_cloud"})).await;
    until_up_to_date(&daemon).await;
    supabase.cut(true);
    let started = std::time::Instant::now();
    for number in 0..5 {
        add_task(&daemon, &format!("Offline {number}")).await;
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "nobody waits for the server"
    );
    let behind = until(&daemon, "behind", |cloud| cloud.get("problem").is_some()).await;
    assert_eq!(behind["waiting"], 5);
    supabase.cut(false);
    supabase.calls();
    // As after saving the connection again: it's tried at once.
    let again = json!({"type": "reload_credentials", "name": "supabase"});
    daemon.connect().await.request(again).await;
    until_up_to_date(&daemon).await;
    assert_eq!(sent(&daemon, "tasks"), 5);
    // And then she's quiet: what she notes about the copy herself doesn't wake her up for another visit.
    let calls = supabase.calls();
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(calls <= 2, "{calls}");
    assert_eq!(supabase.calls(), 0);
}
