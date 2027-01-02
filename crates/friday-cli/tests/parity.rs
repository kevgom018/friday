//! Runs every example in the capability list against a pretend daemon, and checks that it
//! sends the messages the list says (docs/decisions/0017-cli-and-app-parity.md).
#![cfg(unix)]

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use friday_protocol::capabilities::Capability;
use friday_protocol::{PROTOCOL_VERSION, recv, send};
use friday_testkit::{Scratch, Script, words};
use serde_json::{Value, json};
use tokio::io::BufReader;
use tokio::net::UnixListener;

/// These work on this computer's keychain, files and processes, so running them here would
/// be wrong or prove nothing. `cli.rs` tests `config init`, `daemon start` and `restore`.
const NOT_RUN: &[Capability] = &[
    Capability::SaveKey,
    Capability::RemoveKey,
    Capability::InitConfig,
    Capability::StartDaemon,
    Capability::SignIn,
    Capability::SetPassphrase,
    Capability::RestoreBackup,
    Capability::SetUpCloud,
];

type Seen = Arc<Mutex<BTreeSet<String>>>;

/// Notes the kind of every message. It knows one conversation and refuses the rest, which is
/// enough for commands that look something up first.
async fn pretend_daemon(listener: UnixListener, seen: Seen) {
    while let Ok((stream, _)) = listener.accept().await {
        let seen = seen.clone();
        tokio::spawn(async move {
            let (reader, mut writer) = stream.into_split();
            let mut reader = BufReader::new(reader);
            let mut greeted = false;
            while let Ok(Some(Ok(message))) = recv::<_, Value>(&mut reader).await {
                let kind = message["type"].as_str().unwrap().to_string();
                let summary = json!({"id": "ab12-34", "title": null, "source": "cli", "created_at": "",
                    "updated_at": "", "archived": false, "message_count": 0});
                let reply = match kind.as_str() {
                    // The first one is the version check every connection starts with.
                    "status" if !greeted => json!({"type": "status", "state": "ready", "provider": "x",
                        "model": "x", "version": "x", "protocol": PROTOCOL_VERSION}),
                    "list_conversations" => json!({"type": "conversations", "items": [summary]}),
                    "get_conversation" => json!({"type": "conversation", "summary": summary, "transcript": [],
                        "unfinished": "hello?"}),
                    "get_plan" => json!({"type": "plan", "plan": {"blocks": [], "can_undo": false,
                        "without_estimate": 0, "proposal": {"id": "ab12-34", "version": 1, "changes": [],
                            "short": [], "ways_out": [], "later": [], "overdue": [], "limits": {},
                            "created_at": ""}}}),
                    "check_cloud" => json!({"type": "cloud_checked", "items": []}),
                    "find_cloud" => json!({"type": "cloud_found", "found": {"here": [], "seen": "0:",
                        "there": {"counts": [], "bytes": 1}}}),
                    "take_over_cloud" => json!({"type": "cloud_taken_over", "aside": "/x"}),
                    "list_unsent" => json!({"type": "unsent", "items": []}),
                    "list_leftovers" => json!({"type": "leftovers", "items": [
                        {"block": "ab12", "title": "Read", "start": "", "end": "", "because": "asks"}]}),
                    "delete_leftover" => json!({"type": "leftover", "because": "asks", "question": {"id": "q",
                        "product": "x", "tool": "x", "message": "x", "title": "x",
                        "options": [{"value": "ALLOW_ONCE", "label": "Allow once"}]}}),
                    "suggest_milestones" => json!({"type": "milestones",
                        "milestones": [{"title": "Midterm", "target_date": "2027-03-01"}]}),
                    "preview_disconnect" => {
                        json!({"type": "disconnect_preview", "events": 2, "with_notes": 1, "chats": [], "stops_plan_copy": true})
                    }
                    "list_integrations" => json!({"type": "integrations", "items": [{
                        "name": "google", "account": true, "state": "connected", "problem": null, "last_refresh": null, "tools": 0,
                        "calendars": [
                            {"id": "1", "name": "Classes", "chosen": false, "busy_only": false},
                            {"id": "2", "name": "Holidays", "chosen": true, "busy_only": false}]}]}),
                    "list_mail_accounts" => json!({"type": "mail_accounts", "items": [
                        {"id": "1", "name": "University", "chosen": false, "is_outlook": true},
                        {"id": "2", "name": "Home", "chosen": false, "is_outlook": false}]}),
                    _ => json!({"type": "error", "message": "only pretending"}),
                };
                if greeted {
                    seen.lock().unwrap().insert(kind);
                }
                greeted = true;
                if send(&mut writer, &reply).await.is_err() {
                    return;
                }
            }
        });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_send_the_messages_their_capability_lists() {
    let scratch = Scratch::with_config(Script::default(), "");
    let listener = UnixListener::bind(scratch.dir.path().join("fridayd.sock")).unwrap();
    let seen = Seen::default();
    tokio::spawn(pretend_daemon(listener, seen.clone()));

    for capability in Capability::ALL.iter().filter(|known| !NOT_RUN.contains(known)) {
        seen.lock().unwrap().clear();
        for example in capability.cli() {
            let mut command = scratch.command(Path::new(env!("CARGO_BIN_EXE_friday")));
            command
                .args(words(example))
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            tokio::task::spawn_blocking(move || {
                let mut friday = command.spawn().unwrap();
                let _ = friday.stdin.take().unwrap().write_all(b"hello\n");
                friday.wait().unwrap();
            })
            .await
            .unwrap();
        }
        let expected: BTreeSet<_> = capability.messages().iter().map(|kind| kind.to_string()).collect();
        assert_eq!(
            *seen.lock().unwrap(),
            expected,
            "{capability:?}: {:?}",
            capability.cli()
        );
    }
}
