//! The cloud copy with real daemons, and a real Postgres in Docker. Without Docker these tests end at
//! once, except where `FRIDAY_NEEDS_DOCKER` is set, as in CI.
#![cfg(unix)]

use std::path::Path;
use std::time::Duration;

use friday_infrastructure::cloud::script;
use friday_testkit::{COPY_PASSWORD, Daemon, PASSPHRASE, Scratch, Supabase, text};
use serde_json::{Value, json};
use tokio::net::UnixStream;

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

/// Asks until the answer is as it should be, also while the daemon starts again.
async fn until_it_says(daemon: &Daemon, message: Value, is_so: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..600 {
        if UnixStream::connect(daemon.socket()).await.is_ok() {
            let answer = daemon.connect().await.ask(message.clone()).await;
            if let Some(answer) = answer.filter(&is_so) {
                return answer;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{message} never got the answer it should\n{}", daemon.log());
}

/// What the user sees of their records.
async fn shown(daemon: &Daemon) -> Vec<Value> {
    let mut client = daemon.connect().await;
    let mut shown = Vec::new();
    for message in [
        json!({"type": "list_conversations", "search": "zebras"}),
        json!({"type": "list_work", "include_closed": true}),
        json!({"type": "get_plan"}),
        json!({"type": "list_schedule"}),
    ] {
        shown.push(client.request(message).await);
    }
    let chat = &shown[0]["items"][0]["id"];
    assert!(chat.is_string(), "{}", shown[0]);
    shown.push(client.request(json!({"type": "get_conversation", "id": chat})).await);
    // The plan says whether each block is in Google Calendar, which only the first one writes to.
    let plan = shown[2]["plan"].as_object_mut().unwrap();
    plan.remove("calendar");
    for block in plan["blocks"].as_array_mut().unwrap() {
        block.as_object_mut().unwrap().remove("in_calendar");
    }
    shown
}

/// Two scratch instances are two computers.
#[tokio::test(flavor = "multi_thread")]
async fn another_computer_goes_on_and_the_first_only_reads() {
    let Some(supabase) = supabase().await else { return };
    let first = start(&supabase).await;
    let mut client = first.connect().await;
    // Something of everything that runs by itself.
    first
        .script
        .moodle("core_webservice_get_site_info", json!({"userid": 9}));
    first.script.moodle("core_enrol_get_users_courses", json!([]));
    first
        .script
        .moodle("mod_assign_get_assignments", json!({"courses": [], "warnings": []}));
    client
        .request(json!({"type": "connect_integration", "name": "moodle"}))
        .await;
    let token = json!({"access_token": "a-short-token", "token_type": "Bearer", "expires_in": 3599});
    first.script.google("/token", token);
    client.request(json!({"type": "set_plan_calendar", "on": true})).await;
    let due = (chrono::Local::now() + chrono::TimeDelta::days(6))
        .date_naive()
        .to_string();
    client
        .request(json!({"type": "save_task", "title": "Read about zebras", "estimate_minutes": 60, "due": due}))
        .await;
    let plan = client.request(json!({"type": "make_plan"})).await["plan"]["proposal"].clone();
    let approve = json!({"type": "approve_plan", "plan": plan["id"], "version": plan["version"]});
    assert_eq!(client.request(approve).await["type"], "plan");
    first.script.push_title("Zebras");
    first.script.push([text("Zebras have stripes.")]);
    client.send(json!({"type": "chat", "text": "zebras?"})).await;
    client.until("done").await;
    cloud(&first, json!({"type": "turn_on_cloud"})).await;
    let search = json!({"type": "list_conversations", "search": "zebras"});
    until_it_says(&first, search, |chats| chats["items"][0]["title"] == "Zebras").await;
    until_up_to_date(&first).await;

    let second = start(&supabase).await;
    add_task(&second, "Only here").await;
    let found = second.connect().await.request(json!({"type": "find_cloud"})).await;
    let take_over = json!({"type": "take_over_cloud", "seen": found["found"]["seen"]});
    let taken = second.connect().await.request(take_over).await;
    assert_eq!(taken["type"], "cloud_taken_over", "{taken}");
    assert!(taken.get("unsent").is_none());
    until_it_says(&second, json!({"type": "get_cloud"}), |answer| {
        answer["cloud"]["state"] == "on"
    })
    .await;
    assert_eq!(tasks_in(Path::new(taken["aside"].as_str().unwrap())), 1);
    assert_eq!(shown(&first).await, shown(&second).await);

    // The first one doesn't know yet, and something more happens there.
    add_task(&first, "Too late").await;
    until_it_says(&first, json!({"type": "get_cloud"}), |answer| {
        answer["cloud"]["state"] == "taken"
    })
    .await;
    // It starts again to stop what runs by itself.
    let started = async {
        while !first.log().contains("only reads here") || first.log().matches("listening on").count() < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), started)
        .await
        .expect("it never started again");
    until_it_says(&first, json!({"type": "status"}), |_| true).await;
    let asked = (
        first.script.moodle_requests().len(),
        first.script.google_requests().len(),
    );
    for message in [
        json!({"type": "chat", "text": "hi"}),
        json!({"type": "save_task", "title": "No"}),
        json!({"type": "update_settings", "default_provider": "private"}),
        json!({"type": "make_backup"}),
        json!({"type": "refresh_integration", "name": "moodle"}),
        json!({"type": "make_plan"}),
        json!({"type": "turn_off_cloud", "delete": true}),
    ] {
        let refused = first.connect().await.request(message.clone()).await;
        let why = refused["message"].as_str().unwrap_or_default();
        assert!(why.contains("only reads here"), "{message}: {refused}");
    }
    let unsent = first.connect().await.request(json!({"type": "list_unsent"})).await;
    assert_eq!(
        unsent["items"],
        json!([{"what": "tasks", "label": "Too late", "is_deleted": false, "count": 1}])
    );
    let board = first.connect().await.request(json!({"type": "list_work"})).await;
    assert_eq!(
        board["tasks"].as_array().unwrap().len(),
        2,
        "it still shows what it has"
    );

    // The CLI can write to the file without the daemon, where only the database itself can refuse.
    let db = rusqlite::Connection::open(first.dir.path().join("friday.db")).unwrap();
    let refused = db.execute("UPDATE tasks SET title = 'x'", []).unwrap_err().to_string();
    assert!(refused.contains("another computer has taken over"), "{refused}");

    // Nor does anything happen by itself, and the second one goes on meanwhile.
    add_task(&second, "From the second").await;
    until_up_to_date(&second).await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(
        asked,
        (
            first.script.moodle_requests().len(),
            first.script.google_requests().len()
        )
    );
    let checked = second.connect().await.request(json!({"type": "check_cloud"})).await;
    for kind in checked["items"].as_array().unwrap() {
        let differences: Vec<_> = ["different", "only_here", "only_there"]
            .map(|what| kind[what].as_u64().unwrap())
            .into();
        assert_eq!(differences, [0, 0, 0], "{kind}");
    }
    let dump = supabase.dump().to_lowercase();
    assert!(!dump.contains("zebra") && !dump.contains("7a65627261"));
}
