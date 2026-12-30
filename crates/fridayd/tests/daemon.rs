//! End-to-end tests of the daemon over its real socket (docs/ipc-protocol.md).
#![cfg(unix)]

use std::time::Duration;

use friday_testkit::{Daemon, Scratch, Script, stream, text, tool};
use serde_json::json;

#[tokio::test]
async fn a_turn_streams_to_its_client_and_to_subscribers() {
    let daemon = Daemon::start().await;
    let mut watcher = daemon.connect().await;
    assert_eq!(
        watcher.request(json!({"type": "subscribe"})).await,
        json!({"type": "ok"})
    );

    daemon
        .script
        .push([tool("save_task", json!({"title": "Read"})), text("Added it.")]);
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "Add a task to read"})).await;
    let id = client.until("turn_started").await["conversation"].clone();
    assert_eq!(
        client.next().await,
        json!({"type": "tool_started", "name": "save_task", "input": {"title": "Read"}})
    );
    assert_eq!(
        client.next().await,
        json!({"type": "tool_finished", "name": "save_task", "ok": true})
    );
    assert_eq!(client.until("text").await["text"], "Added it.");
    assert_eq!(client.next().await, json!({"type": "done", "text": "Added it."}));

    let started = watcher.until("turn_started").await;
    assert_eq!(started["conversation"], id);
    assert_eq!(started["text"], "Add a task to read");
    assert_eq!(started["source"], "cli");
    assert_eq!(watcher.until("tool_started").await["name"], "save_task");
    assert_eq!(watcher.until("text").await["text"], "Added it.");
    assert_eq!(watcher.until("turn_finished").await["ok"], true);

    let shown = client
        .request(json!({"type": "get_conversation", "conversation": id}))
        .await;
    assert_eq!(shown["summary"]["title"], "Add a task to read");
    assert_eq!(shown["summary"]["message_count"], 4);
    let kinds: Vec<_> = shown["transcript"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].clone())
        .collect();
    assert_eq!(kinds, ["user", "tool_call", "tool_result", "assistant"]);
}

#[tokio::test]
async fn conversations_are_renamed_archived_and_searched() {
    let daemon = Daemon::start().await;
    daemon.script.push([text("Hello!")]);
    let mut client = daemon.connect().await;
    client
        .send(json!({"type": "chat", "text": "Hi", "source": "app"}))
        .await;
    let id = client.until("turn_started").await["conversation"]
        .as_str()
        .unwrap()
        .to_string();
    client.until("done").await;

    let short = &id[..8];
    let ok = json!({"type": "ok"});
    assert_eq!(
        client
            .request(json!({"type": "rename_conversation", "conversation": short, "title": "Greetings"}))
            .await,
        ok
    );
    let found = client
        .request(json!({"type": "list_conversations", "search": "greet"}))
        .await;
    assert_eq!(found["items"][0]["title"], "Greetings");
    assert_eq!(found["items"][0]["source"], "app");
    assert_eq!(
        client
            .request(json!({"type": "archive_conversation", "conversation": short}))
            .await,
        ok
    );
    assert_eq!(
        client.request(json!({"type": "list_conversations"})).await["items"],
        json!([])
    );
    let all = client
        .request(json!({"type": "list_conversations", "include_archived": true}))
        .await;
    assert_eq!(all["items"][0]["archived"], true);
    let missing = client
        .request(json!({"type": "get_conversation", "conversation": "zzzz"}))
        .await;
    assert_eq!(
        missing,
        json!({"type": "error", "message": "no conversation matches `zzzz`"})
    );
}

#[tokio::test]
async fn the_model_names_new_conversations_but_not_renamed_ones() {
    let daemon = Daemon::start().await;
    let mut watcher = daemon.connect().await;
    watcher.request(json!({"type": "subscribe"})).await;
    daemon.script.push([text("On Friday."), text("Yes.")]);
    daemon.script.push_title("\"Calculus exam date\"");
    let mut client = daemon.connect().await;
    client
        .send(json!({"type": "chat", "text": "so when is that exam again?"}))
        .await;
    let id = client.until("turn_started").await["conversation"].clone();
    client.until("done").await;
    watcher.until("turn_finished").await;
    let named = watcher.until("conversation_updated").await["conversation"].clone();
    assert_eq!(named["title"], "Calculus exam date");

    client
        .request(json!({"type": "rename_conversation", "conversation": id, "title": "Mine"}))
        .await;
    daemon.script.push_title("Not this");
    client
        .send(json!({"type": "chat", "conversation": id, "text": "sure?"}))
        .await;
    client.until("done").await;
    let shown = client
        .request(json!({"type": "get_conversation", "conversation": id}))
        .await;
    assert_eq!(shown["summary"]["title"], "Mine");
}

#[tokio::test]
async fn deleting_a_conversation_tells_every_client() {
    let daemon = Daemon::start().await;
    daemon.script.push([text("Hello!")]);
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "Hi"})).await;
    let id = client.until("turn_started").await["conversation"].clone();
    client.until("done").await;
    let mut watcher = daemon.connect().await;
    watcher.request(json!({"type": "subscribe"})).await;
    let delete = json!({"type": "delete_conversation", "conversation": id});
    assert_eq!(client.request(delete.clone()).await, json!({"type": "ok"}));
    assert_eq!(watcher.until("conversation_deleted").await["conversation"], id);
    let all = json!({"type": "list_conversations", "include_archived": true});
    assert_eq!(client.request(all).await["items"], json!([]));
    assert_eq!(client.request(delete).await["type"], "error");
}

#[tokio::test]
async fn a_failed_turn_saves_nothing() {
    let daemon = Daemon::start().await;
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "Hi"})).await; // the script is empty: the model fails
    let id = client.until("turn_started").await["conversation"].clone();
    assert!(client.until("error").await["message"].as_str().unwrap().contains("500"));
    let shown = client
        .request(json!({"type": "get_conversation", "conversation": id}))
        .await;
    assert_eq!(shown["transcript"], json!([]));
}

#[tokio::test]
async fn side_effects_wait_for_confirmation() {
    let daemon = Daemon::start().await;
    let note = json!({"text": "Buy milk"});
    daemon.script.push([tool("save_note", note.clone()), text("Saved.")]);
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "Remember milk"})).await;
    let request = client.until("confirm_request").await;
    assert_eq!(request["tool"], "save_note");
    assert_eq!(request["input"], note);
    assert!(!daemon.dir.path().join("notes.md").exists());
    client
        .send(json!({"type": "answer_approval", "approval": request["approval"], "approve": true}))
        .await;
    let resolved = client.next().await;
    assert_eq!(
        (&resolved["type"], &resolved["approved"], &resolved["by"]),
        (&json!("approval_resolved"), &json!(true), &json!("cli"))
    );
    client.until("done").await;
    let notes = std::fs::read_to_string(daemon.dir.path().join("notes.md")).unwrap();
    assert!(notes.contains("Buy milk"));
}

#[tokio::test]
async fn an_approval_is_answered_from_another_client() {
    let daemon = Daemon::start().await;
    let mut app = daemon.connect().await;
    app.request(json!({"type": "subscribe"})).await;
    daemon
        .script
        .push([tool("save_note", json!({"text": "milk"})), text("Saved.")]);
    let mut cli = daemon.connect().await;
    cli.send(json!({"type": "chat", "text": "Remember milk"})).await;

    let approval = app.until("confirm_requested").await["approval"].clone();
    assert_eq!(approval["tool"], "save_note");
    let mut other = daemon.connect().await;
    let waiting = other.request(json!({"type": "list_approvals"})).await;
    assert_eq!(waiting["items"], json!([approval]));
    let answer = json!({"type": "answer_approval", "approval": approval["id"], "approve": true, "source": "app"});
    assert_eq!(other.request(answer.clone()).await, json!({"type": "ok"}));

    assert_eq!(cli.until("approval_resolved").await["by"], "app");
    assert_eq!(cli.until("done").await["text"], "Saved.");
    assert_eq!(app.until("approval_resolved").await["by"], "app");
    // Too late: only the first answer counts.
    let late = other.request(answer).await;
    assert!(late["message"].as_str().unwrap().contains("already"), "{late}");
}

#[tokio::test]
async fn a_turn_finishes_after_its_client_leaves() {
    let daemon = Daemon::start().await;
    let mut app = daemon.connect().await;
    app.request(json!({"type": "subscribe"})).await;
    daemon
        .script
        .push([tool("save_note", json!({"text": "milk"})), text("Saved.")]);
    let mut cli = daemon.connect().await;
    cli.send(json!({"type": "chat", "text": "Remember milk"})).await;
    let approval = cli.until("confirm_request").await["approval"].clone();
    drop(cli);

    let mut other = daemon.connect().await;
    let id = other.request(json!({"type": "list_conversations"})).await["items"][0]["id"].clone();
    let open = json!({"type": "get_conversation", "conversation": id});
    assert_eq!(
        other.request(open.clone()).await["active_turn"],
        json!({"text": "Remember milk", "source": "cli"})
    );
    other
        .request(json!({"type": "answer_approval", "approval": approval, "approve": true}))
        .await;
    assert_eq!(app.until("turn_finished").await["ok"], true);
    let finished = other.request(open).await;
    assert_eq!(finished["summary"]["message_count"], 4);
    assert_eq!(finished.get("active_turn"), None);
}

#[tokio::test]
async fn a_turn_can_be_stopped_by_its_client_or_another() {
    let daemon = Daemon::start().await;
    let mut other = daemon.connect().await;
    for stopped_by_starter in [true, false] {
        daemon.script.push([tool("save_note", json!({"text": "milk"}))]);
        let mut cli = daemon.connect().await;
        cli.send(json!({"type": "chat", "text": "Remember milk"})).await;
        let id = cli.until("turn_started").await["conversation"].clone();
        cli.until("confirm_request").await;
        let stop = json!({"type": "cancel_turn", "conversation": id});
        if stopped_by_starter {
            // Anything else has to wait, and doesn't disturb the turn.
            assert_eq!(cli.request(json!({"type": "list_work"})).await["type"], "rejected");
            assert_eq!(cli.request(json!({"type": "nonsense"})).await["type"], "rejected");
            cli.send(stop.clone()).await;
        } else {
            assert_eq!(other.request(stop.clone()).await, json!({"type": "ok"}));
        }
        let withdrawn = cli.until("approval_resolved").await;
        assert_eq!(withdrawn.get("approved"), None);
        assert_eq!(cli.next().await, json!({"type": "cancelled"}));
        let shown = cli
            .request(json!({"type": "get_conversation", "conversation": id}))
            .await;
        assert_eq!(shown["transcript"], json!([]));
        assert_eq!(other.request(stop).await["type"], "error");
    }
}

#[tokio::test]
async fn the_board_schedule_and_audit_log_are_served() {
    let daemon = Daemon::start().await;
    let mut app = daemon.connect().await;
    app.request(json!({"type": "subscribe"})).await;
    let mut client = daemon.connect().await;
    let goal = client
        .request(json!({"type": "save_goal", "title": "Pass Calculus"}))
        .await["goal"]
        .clone();
    let updated = app.until("work_updated").await;
    assert_eq!((&updated["item"], &updated["title"]), (&json!("goal"), &goal["title"]));
    let task = client
        .request(json!({"type": "save_task", "title": "Read", "goal_id": goal["id"], "due": "2027-01-15"}))
        .await["task"]
        .clone();
    assert_eq!((&task["status"], &task["goal_id"]), (&json!("todo"), &goal["id"]));
    let paused = client
        .request(json!({"type": "save_task", "id": task["id"], "status": "paused", "due": ""}))
        .await["task"]
        .clone();
    assert_eq!((&paused["status"], &paused["due"]), (&json!("paused"), &json!(null)));
    let bad = client
        .request(json!({"type": "save_task", "id": task["id"], "priority": 9}))
        .await;
    assert!(bad["message"].as_str().unwrap().contains("priority must be"), "{bad}");
    client
        .request(json!({"type": "save_goal", "id": goal["id"], "status": "dropped"}))
        .await;
    let open = client.request(json!({"type": "list_work"})).await;
    assert_eq!((&open["goals"], &open["tasks"][0]["id"]), (&json!([]), &task["id"]));
    let all = client
        .request(json!({"type": "list_work", "include_closed": true}))
        .await;
    assert_eq!(all["goals"][0]["status"], "dropped");

    // Friday's own work is audited; the edits above aren't in the log.
    let event = json!({"title": "Exam", "start": "2027-01-15T09:00"});
    daemon.script.push([tool("save_event", event.clone()), text("Done.")]);
    client.send(json!({"type": "chat", "text": "Add my exam"})).await;
    client.until("done").await;
    app.until("schedule_updated").await;
    let schedule = client
        .request(json!({"type": "list_schedule", "from": "2027-01-11", "days": 7}))
        .await;
    assert_eq!(schedule["events"][0]["title"], "Exam");
    let audit = client.request(json!({"type": "list_audit"})).await;
    assert_eq!(audit["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&audit["items"][0]["tool"], &audit["items"][0]["input"]),
        (&json!("save_event"), &event)
    );
    let declined = client
        .request(json!({"type": "list_audit", "outcome": "declined"}))
        .await;
    assert_eq!(declined["items"], json!([]));
}

#[tokio::test]
async fn settings_apply_at_once_and_never_include_addresses() {
    let daemon = Daemon::start().await;
    let mut client = daemon.connect().await;
    let before = client.request(json!({"type": "get_settings"})).await;
    assert_eq!(
        before["settings"]["providers"],
        json!([{"name": "fake", "model": "fake-1"}])
    );
    let edit = json!({"type": "update_settings", "models": {"fake": "fake-2"}, "user_name": "boss"});
    let after = client.request(edit).await;
    assert_eq!(after["settings"]["user_name"], "boss");
    for _ in 0..100 {
        let status = client.request(json!({"type": "status"})).await;
        if status["state"] == "ready" {
            assert_eq!(
                (&status["model"], &status["key"]),
                (&json!("fake-2"), &json!("environment"))
            );
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    daemon.script.push([text("Hi, boss.")]);
    client.send(json!({"type": "chat", "text": "Hi"})).await;
    client.until("done").await;

    let file = daemon.dir.path().join("friday.toml");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(
        saved.contains("# my notes") && saved.contains("\"fake-2\" # the model"),
        "{saved}"
    );
    // A provider's address can't be changed from a client.
    let sneaky = json!({"type": "update_settings", "base_url": "http://elsewhere"});
    assert_eq!(client.request(sneaky).await["type"], "error");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), saved);
}

#[tokio::test]
async fn it_runs_without_a_working_provider_and_says_what_is_missing() {
    let config = "default_provider = \"nope\"\n";
    let daemon = Daemon::start_in(Scratch::with_config(Script::default(), config)).await;
    let mut client = daemon.connect().await;
    let mut status = client.request(json!({"type": "status"})).await;
    for _ in 0..100 {
        if status["state"] != "loading" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        status = client.request(json!({"type": "status"})).await;
    }
    assert_eq!(status["state"], "needs_setup");
    assert!(status["problem"].as_str().unwrap().contains("nope"), "{status}");
    // The rest works, and a message that makes no sense doesn't end the connection.
    assert_eq!(client.request(json!({"type": "list_work"})).await["type"], "work");
    client.send_raw("nonsense").await;
    assert_eq!(client.next().await["type"], "error");
    client.send(json!({"type": "chat", "text": "Hi"})).await;
    client.until("turn_started").await;
    assert_eq!(client.next().await["type"], "error");
}

/// Subscribers would take it for the end of another turn in that conversation.
#[tokio::test]
async fn a_turn_that_never_began_is_not_announced_as_finished() {
    let config = "default_provider = \"nope\"\n";
    let daemon = Daemon::start_in(Scratch::with_config(Script::default(), config)).await;
    let mut watcher = daemon.connect().await;
    watcher.request(json!({"type": "subscribe"})).await;
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "hello"})).await;
    client.until("error").await;
    client.request(json!({"type": "save_goal", "title": "Rest"})).await;
    loop {
        let event = watcher.next().await["event"].clone();
        assert_ne!(event["kind"], "turn_finished");
        if event["kind"] == "work_updated" {
            break;
        }
    }
}

#[tokio::test]
async fn words_arrive_as_they_are_written() {
    let daemon = Daemon::start().await;
    let mut app = daemon.connect().await;
    app.request(json!({"type": "subscribe"})).await;
    daemon.script.push([stream(&["Good ", "morning, ", "boss."])]);
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "Hi"})).await;
    client.until("turn_started").await;
    for piece in ["Good ", "morning, ", "boss."] {
        assert_eq!(client.next().await, json!({"type": "text_delta", "text": piece}));
    }
    assert_eq!(
        client.next().await,
        json!({"type": "text", "text": "Good morning, boss."})
    );
    assert_eq!(client.next().await["type"], "done");
    assert_eq!(app.until("text_delta").await["text"], "Good ");
    assert_eq!(app.until("text").await["text"], "Good morning, boss.");
}

#[tokio::test]
async fn servers_that_cannot_stream_send_the_whole_reply() {
    let daemon = Daemon::start().await;
    let mut client = daemon.connect().await;
    for refuse in [false, true] {
        // First a server that ignores the request for a stream, then one that refuses it.
        if refuse {
            daemon.script.refuse_streams();
        }
        daemon.script.push([text("All at once."), text("Again.")]);
        for said in ["All at once.", "Again."] {
            client.send(json!({"type": "chat", "text": "Hi"})).await;
            client.until("turn_started").await;
            assert_eq!(client.next().await, json!({"type": "text", "text": said}));
            assert_eq!(client.next().await, json!({"type": "done", "text": said}));
        }
    }
}

#[tokio::test]
async fn a_reply_can_be_stopped_halfway() {
    let daemon = Daemon::start().await;
    let long = vec!["word "; 200];
    daemon.script.push([stream(&long)]);
    let mut client = daemon.connect().await;
    client.send(json!({"type": "chat", "text": "Talk"})).await;
    let id = client.until("turn_started").await["conversation"].clone();
    client.until("text_delta").await;
    client.send(json!({"type": "cancel_turn", "conversation": id})).await;
    client.until("cancelled").await;
    let shown = client
        .request(json!({"type": "get_conversation", "conversation": id}))
        .await;
    assert_eq!(shown["transcript"], json!([]));
}
