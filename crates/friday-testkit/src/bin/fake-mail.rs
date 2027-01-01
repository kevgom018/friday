//! A pretend `osascript` with a pretend Mail app behind it, for tests. It answers the steps of
//! `mac_mail/mail.applescript` from a JSON file, which a test can change, and writes down what it was asked.
//!
//! `fake-mail FILE - STEP SECONDS ARGUMENTS...`, or `fake-mail FILE open`. In the file: `open`, `refuses` and `hangs`
//! say how Mail is, and `accounts` what it has. Each has an `id`, a `name`, a `kind` and `folders`, with a `name` and
//! `mail`, newest first.

use std::io::{Read, Write};
use std::time::Duration;

use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file = &args[0];
    let mut state: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(format!("{file}.log"))
        .unwrap();
    writeln!(log, "{}", args[1..].join(" ")).unwrap();
    if args[1] == "open" {
        state["open"] = json!(state["opens"] != json!(false));
        std::fs::write(file, state.to_string()).unwrap();
        return;
    }
    // What was given is the script, and what the user looks for isn't in it.
    let mut script = String::new();
    std::io::stdin().read_to_string(&mut script).unwrap();
    assert!(script.contains("com.apple.mail"));
    if state["open"] != true {
        fail(-600);
    }
    if state["refuses"] == true {
        fail(-1743);
    }
    if state["hangs"] == true {
        std::thread::sleep(Duration::from_secs(600));
    }
    println!("{}", answer(&state, &args[2], &args[4..]));
}

/// As `osascript` does, with a name in the message that must go no further.
fn fail(code: i32) -> ! {
    eprintln!("-:1:2: execution error: Mail got an error with “Secret Name”. ({code})");
    std::process::exit(1)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn has_id(email: &Value, given: &str) -> bool {
    given.parse().is_ok_and(|id: i64| email["id"] == id)
}

fn answer(state: &Value, step: &str, args: &[String]) -> Value {
    if step == "accounts" {
        let account = |one: &Value| json!({"id": one["id"], "name": one["name"], "kind": one["kind"]});
        return list(&state["accounts"]).iter().map(account).collect();
    }
    let account = list(&state["accounts"]).iter().find(|one| one["id"] == *args[0]);
    let Some(account) = account else { fail(1001) };
    let folders = list(&account["folders"]);
    let all = || folders.iter().flat_map(|folder| list(&folder["mail"]));
    match step {
        "check" => json!({}),
        "nested" => json!({ "nested": 2, "listed": 2 }),
        "headers" => {
            let most: usize = args[1].parse().unwrap();
            let folder = |(index, folder): (usize, &Value)| {
                let mail = list(&folder["mail"]);
                let each = |field: &str| {
                    mail.iter()
                        .take(most)
                        .map(|email| email[field].clone())
                        .collect::<Value>()
                };
                json!({
                    "name": folder["name"], "place": index + 1, "total": mail.len(), "ids": each("id"),
                    "dates": each("date"), "senders": each("from"), "subjects": each("subject"), "marks": each("is_read"),
                })
            };
            let folders: Value = folders.iter().enumerate().map(folder).collect();
            json!({ "folders": folders, "stopped_early": false })
        }
        "texts" => {
            let wanted = args[2..].chunks(3).filter_map(|one| {
                let email = all().find(|email| has_id(email, &one[2]))?;
                Some(json!({ "id": email["id"], "text": email["text"], "to": "me@example.com" }))
            });
            wanted.collect()
        }
        "read" => {
            let Some(email) = all().find(|email| has_id(email, &args[2])) else {
                fail(1002)
            };
            let mut email = email.clone();
            email["to"] = json!("me@example.com");
            email["attachments"] = json!(1);
            email
        }
        _ => fail(1000),
    }
}
