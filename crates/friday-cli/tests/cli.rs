//! Runs the real `friday` against a scratch `fridayd`, and without one.
#![cfg(unix)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use friday_testkit::{Daemon, PASSPHRASE, Scratch, program, text, tool};
use serde_json::json;

/// Runs `friday` with these arguments and lines typed on stdin; returns what it printed.
async fn friday(scratch: &Scratch, args: &[&str], typed: &str) -> (bool, String) {
    let mut command: Command = scratch.command(Path::new(env!("CARGO_BIN_EXE_friday")));
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let typed = typed.to_string();
    // On another thread, because the fake model needs this one.
    tokio::task::spawn_blocking(move || {
        let mut process = command.spawn().unwrap();
        process.stdin.take().unwrap().write_all(typed.as_bytes()).unwrap();
        let output = process.wait_with_output().unwrap();
        let text = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(text).unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn chats_ask_and_history_are_the_same_with_and_without_a_daemon() {
    let daemon = Daemon::start().await;
    let alone = Scratch::new().await;
    let mut seen = Vec::new();
    for scratch in [&*daemon, &alone] {
        scratch.script.push([
            tool("save_note", json!({"text": "milk"})),
            text("Saved."),
            text("Hello again."),
        ]);
        let (ok, asked) = friday(scratch, &["ask", "Remember", "milk"], "y\n").await;
        assert!(ok, "{asked}");
        assert!(asked.contains("Friday wants to run `save_note` with {\"text\":\"milk\"}"));
        assert!(asked.contains("friday> Saved."));
        assert!(scratch.dir.path().join("notes.md").exists());

        let (_, chatted) = friday(scratch, &["chat", "--resume"], "Hi\n/quit\n").await;
        assert!(chatted.contains("you> Remember milk"), "{chatted}");
        assert!(chatted.contains("friday> Hello again."), "{chatted}");

        let (_, listed) = friday(scratch, &["history", "milk"], "").await;
        assert!(listed.contains("6 msgs  Remember milk"), "{listed}");
        let (_, shown) = friday(scratch, &["show", &listed[..8]], "").await;
        assert!(shown.contains("  · save_note"), "{shown}");
        // The heading has the id and time, which differ.
        seen.push(shown.lines().skip(1).map(str::to_string).collect::<Vec<_>>());
    }
    assert_eq!(seen[0], seen[1]);
}

#[tokio::test]
async fn a_failed_question_can_be_carried_on() {
    let scratch = Scratch::new().await;
    // After the tool has run, the model is gone.
    scratch.script.push([tool("list_work", json!({}))]);
    let (ok, asked) = friday(&scratch, &["ask", "What is due?"], "").await;
    assert!(!ok && asked.contains("`friday retry` carries on"), "{asked}");
    let (_, listed) = friday(&scratch, &["history"], "").await;
    let (_, shown) = friday(&scratch, &["show", &listed[..8]], "").await;
    assert!(shown.contains(&format!("`friday retry {}`", &listed[..8])), "{shown}");

    let (_, chatted) = friday(&scratch, &["chat", "--resume"], "/retry\n/quit\n").await;
    assert!(chatted.contains("/retry carries on from there"), "{chatted}");
    scratch.script.push([text("Nothing.")]);
    let (ok, retried) = friday(&scratch, &["retry"], "").await;
    assert!(ok && retried.contains("friday> Nothing."), "{retried}");
    let (ok, again) = friday(&scratch, &["retry"], "").await;
    assert!(!ok && again.contains("nothing to carry on with"), "{again}");
}

#[tokio::test]
async fn failures_are_explained() {
    let scratch = Scratch::new().await;
    let (ok, shown) = friday(&scratch, &["show", "zzzz"], "").await;
    assert!(!ok && shown.contains("no conversation matches `zzzz`"), "{shown}");
    let (ok, resumed) = friday(&scratch, &["chat", "--resume"], "").await;
    assert!(
        !ok && resumed.contains("there is no conversation to resume yet"),
        "{resumed}"
    );
    let (ok, status) = friday(&scratch, &["status"], "").await;
    assert!(ok && status.contains("fridayd is not running"), "{status}");
}

#[tokio::test]
async fn records_are_kept_from_the_command_line() {
    let daemon = Daemon::start().await;
    let run = async |line: &str| {
        let words = friday_testkit::words(line);
        let args: Vec<_> = words.iter().map(String::as_str).collect();
        friday(&daemon, &args, "").await
    };
    let (_, goal) = run("goal add 'Pass Calculus' --target 2027-05-20").await;
    assert!(goal.contains("active") && goal.contains("by 2027-05-20"), "{goal}");
    let (_, task) = run(&format!(
        "task add 'Read chapter 7' --priority high --due 2027-01-15 --minutes 90 --goal {}",
        &goal[..8]
    ))
    .await;
    let (_, board) = run("board").await;
    assert!(
        board.contains("Read chapter 7  high priority, due 2027-01-15, 1 h 30 min, for Pass Calculus"),
        "{board}"
    );
    let (_, edited) = run(&format!("task edit {} --status paused --due ''", &task[..8])).await;
    assert!(edited.contains("paused") && !edited.contains("due"), "{edited}");
    run(&format!("goal edit {} --status dropped", &goal[..8])).await;
    assert!(!run("board").await.1.contains("Goals"));
    assert!(run("board --all").await.1.contains("dropped"));
    let (ok, bad) = run(&format!("task edit {} --due someday", &task[..8])).await;
    assert!(!ok && bad.contains("`someday` is not a due date"), "{bad}");

    daemon.script.push([
        tool(
            "save_event",
            json!({"title": "Exam", "start": "2027-01-15T09:00", "location": "Room 204"}),
        ),
        text("Added."),
    ]);
    run("ask 'add my exam'").await;
    let (_, schedule) = run("schedule --from 2027-01-11").await;
    assert!(
        schedule.contains("2027-01-15  09:00–10:00  Exam  Room 204"),
        "{schedule}"
    );
    let (_, audit) = run("audit").await;
    assert!(audit.contains("save_event") && audit.contains("ok"), "{audit}");
    assert!(!run("audit --outcome declined").await.1.contains("save_event"));
}

#[tokio::test]
async fn conversations_are_renamed_archived_and_deleted() {
    let daemon = Daemon::start().await;
    daemon.script.push([text("Hello.")]);
    friday(&daemon, &["ask", "hi"], "").await;
    let (_, listed) = friday(&daemon, &["history"], "").await;
    let id = &listed[..8];
    friday(&daemon, &["rename", id, "Small", "talk"], "").await;
    friday(&daemon, &["archive", id], "").await;
    assert!(!friday(&daemon, &["history"], "").await.1.contains("Small talk"));
    assert!(
        friday(&daemon, &["history", "--all"], "")
            .await
            .1
            .contains("Small talk [archived]")
    );
    friday(&daemon, &["unarchive", id], "").await;
    assert!(friday(&daemon, &["history"], "").await.1.contains("Small talk"));

    let (_, kept) = friday(&daemon, &["delete", id], "\n").await;
    assert!(kept.contains("Small talk") && kept.contains("Kept."), "{kept}");
    let (_, deleted) = friday(&daemon, &["delete", id], "y\n").await;
    assert!(deleted.contains("Deleted."), "{deleted}");
    let (ok, again) = friday(&daemon, &["delete", id, "--yes"], "").await;
    assert!(!ok && again.contains("no conversation matches"), "{again}");
}

#[tokio::test]
async fn an_approval_answered_elsewhere_closes_the_question() {
    let daemon = Daemon::start().await;
    daemon
        .script
        .push([tool("save_note", json!({"text": "milk"})), text("Saved.")]);
    let mut asking = daemon.command(Path::new(env!("CARGO_BIN_EXE_friday")));
    // Its stdin stays open and silent, like a terminal nobody is typing in.
    let mut asking = asking
        .args(["ask", "remember milk"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let waiting = async {
        loop {
            let (_, listed) = friday(&daemon, &["approvals"], "").await;
            if listed.contains("save_note") {
                return listed;
            }
        }
    };
    let listed = tokio::time::timeout(Duration::from_secs(10), waiting).await.unwrap();
    let (ok, _) = friday(&daemon, &["approve", &listed[..8]], "").await;
    assert!(ok);
    let stdin = asking.stdin.take();
    let output = tokio::task::spawn_blocking(move || asking.wait_with_output().unwrap())
        .await
        .unwrap();
    drop(stdin);
    let output = String::from_utf8(output.stdout).unwrap();
    assert!(output.contains("Approved from another client (cli)."), "{output}");
    assert!(output.contains("friday> Saved."), "{output}");
}

#[tokio::test]
async fn settings_are_changed_and_a_missing_config_created() {
    let daemon = Daemon::start().await;
    let (_, shown) = friday(
        &daemon,
        &["settings", "set", "--model", "fake-2", "--user-name", "boss"],
        "",
    )
    .await;
    assert!(
        shown.contains("* fake       fake-2") && shown.contains("user name   boss"),
        "{shown}"
    );
    let file = daemon.dir.path().join("friday.toml");
    std::fs::remove_file(&file).unwrap();
    friday(&daemon, &["config", "init"], "").await;
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .contains("# Friday configuration.")
    );
}

#[tokio::test]
async fn a_local_model_that_answers_is_named() {
    let (scratch, line) = Scratch::with_local_model().await;
    let daemon = Daemon::start_in(scratch).await;
    line.cut(true);
    daemon.script.push([text("Hello.")]);
    let (_, said) = friday(&daemon, &["ask", "hi"], "").await;
    let notice = "fake-1 can't be reached, so local-1 on this computer answers";
    assert!(said.contains(notice) && said.contains("Hello."), "{said}");
    let (_, status) = friday(&daemon, &["status"], "").await;
    assert!(
        status.contains("(local / local-1") && status.contains(notice),
        "{status}"
    );

    let (_, shown) = friday(&daemon, &["settings", "set", "--offline-provider", ""], "").await;
    assert!(!shown.contains("offline "), "{shown}");
    let (_, shown) = friday(&daemon, &["settings", "set", "--offline-provider", "local"], "").await;
    assert!(shown.contains("offline     local"), "{shown}");
}

#[tokio::test]
async fn the_daemon_is_started_on_request() {
    program("fridayd"); // `friday daemon start` looks for it beside itself
    let scratch = Scratch::new().await;
    let socket = scratch.dir.path().join("other.sock");
    let start = ["--socket", socket.to_str().unwrap(), "daemon", "start"];
    let (ok, started) = friday(&scratch, &start, "").await;
    let (_, again) = friday(&scratch, &start, "").await;
    // It outlives the command that started it, so it has to be found to be stopped.
    let stopped = Command::new("pkill").arg("-f").arg(&socket).status().unwrap();
    assert!(ok && started.contains("is running (fake / fake-1"), "{started}");
    assert!(again.contains("already running"), "{again}");
    assert!(stopped.success());
}

#[tokio::test]
async fn integrations_are_connected_refreshed_and_disconnected() {
    let daemon = Daemon::start().await;
    let (_, none) = friday(&daemon, &["integrations"], "").await;
    assert!(none.contains("[integrations.NAME]"), "{none}");
    // Its own program, so it can go missing.
    let server = daemon.dir.path().join("server");
    std::fs::copy(program("fake-mcp"), &server).unwrap();
    daemon.integrate_program("fake", &server, "good", false);

    let (ok, connected) = friday(&daemon, &["integrations", "connect", "fake"], "").await;
    assert!(
        ok && connected.contains("connected") && connected.contains("7 tools"),
        "{connected}"
    );
    daemon
        .script
        .push([tool("fake__send", json!({"text": "hi"})), text("Sent.")]);
    let (_, asked) = friday(&daemon, &["ask", "send it"], "y\n").await;
    assert!(
        asked.contains("`fake__send`") && asked.contains("friday> Sent."),
        "{asked}"
    );

    std::fs::remove_file(&server).unwrap();
    friday(&daemon, &["integrations", "disconnect", "fake"], "").await;
    let (ok, missing) = friday(&daemon, &["integrations", "connect", "fake"], "").await;
    assert!(!ok && missing.contains("there is no program"), "{missing}");
    let (_, listed) = friday(&daemon, &["integrations"], "").await;
    assert!(listed.contains("not connected"), "{listed}");
    let (ok, unknown) = friday(&daemon, &["integrations", "refresh", "other"], "").await;
    assert!(!ok && unknown.contains("[integrations.other]"), "{unknown}");
}

#[tokio::test]
async fn a_backup_is_restored_here_and_on_another_computer() {
    let daemon = Daemon::start().await;
    daemon
        .script
        .push([tool("save_note", json!({"text": "milk"})), text("Saved.")]);
    friday(&daemon, &["ask", "Remember milk"], "y\n").await;
    let (ok, made) = friday(&daemon, &["backup"], "").await;
    assert!(ok && made.contains("checked that it opens"), "{made}");
    let name = made.split_whitespace().find(|word| word.ends_with(".tar.age")).unwrap();
    let (_, status) = friday(&daemon, &["status"], "").await;
    assert!(status.contains("Backups: off, last on 20"), "{status}");
    let (ok, on) = friday(&daemon, &["backup", "on", "--keep", "3"], "").await;
    assert!(
        ok && on.contains("Every night: on") && on.contains("the last 3"),
        "{on}"
    );

    let (_, listed) = friday(&daemon, &["history"], "").await;
    friday(&daemon, &["delete", &listed[..8], "--yes"], "").await;
    let typed = |answer: &str| format!("{PASSPHRASE}\n{answer}\n");
    let (ok, wrong) = friday(&daemon, &["restore", name], "something else\nyes\n").await;
    assert!(!ok && wrong.contains("passphrase"), "{wrong}");
    let (ok, kept) = friday(&daemon, &["restore", name], &typed("y")).await;
    assert!(
        ok && kept.contains("with 1 conversation,") && kept.contains("Nothing changed."),
        "{kept}"
    );
    assert!(!friday(&daemon, &["history"], "").await.1.contains("Remember milk"));

    let (ok, restored) = friday(&daemon, &["restore", name], &typed("yes")).await;
    assert!(ok && restored.contains("before-restore-"), "{restored}");
    // The daemon is back, with the backup in it.
    let (_, listed) = friday(&daemon, &["history"], "").await;
    assert!(listed.contains("Remember milk"), "{listed}");
    let (_, status) = friday(&daemon, &["status"], "").await;
    assert!(status.contains("is running"), "{status}");
    // The settings are those of the backup, too.
    assert!(status.contains("Backups: off"), "{status}");

    // With only the file and the passphrase, and nothing running.
    let elsewhere = Scratch::new().await;
    let file = daemon.dir.path().join("backups").join(name);
    let (ok, restored) = friday(&elsewhere, &["restore", file.to_str().unwrap()], &typed("yes")).await;
    assert!(ok, "{restored}");
    assert!(friday(&elsewhere, &["history"], "").await.1.contains("Remember milk"));
    assert!(
        std::fs::read_to_string(elsewhere.dir.path().join("notes.md"))
            .unwrap()
            .contains("milk")
    );
}

#[tokio::test]
async fn an_account_in_the_mail_app_is_chosen() {
    let daemon = Daemon::start().await;
    let account = |id: &str, name: &str, kind: &str| json!({"id": id, "name": name, "kind": kind, "folders": []});
    let file = daemon
        .scratch
        .with_mail_app(&json!({"open": true, "refuses": true, "accounts": [
        account("id-1", "School", "unknown"), account("id-2", "Home", "other")]}));
    let (ok, refused) = friday(&daemon, &["integrations", "connect", "mail"], "").await;
    assert!(!ok && refused.contains("Privacy & Security → Automation"), "{refused}");
    let state = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, state.replace("\"refuses\":true", "\"refuses\":false")).unwrap();

    let (ok, connected) = friday(&daemon, &["integrations", "connect", "mail"], "1\n\n").await;
    assert!(
        ok && connected.contains("`School` in the Mail app, your Outlook mail"),
        "{connected}"
    );
    assert!(!connected.contains("id-1"), "{connected}");
    let (ok, changed) = friday(&daemon, &["integrations", "mail", "--read", "home"], "").await;
    assert!(ok && changed.contains("reading `Home` in the Mail app"), "{changed}");
    assert!(!changed.contains("your Outlook"), "{changed}");
    let (_, listed) = friday(&daemon, &["integrations", "mail"], "").await;
    assert!(
        listed.contains("[x] 2. Home") && listed.contains("[ ] 1. School"),
        "{listed}"
    );
    let (ok, unknown) = friday(&daemon, &["integrations", "mail", "--read", "Work"], "").await;
    assert!(!ok && unknown.contains("no account `Work`"), "{unknown}");
}
