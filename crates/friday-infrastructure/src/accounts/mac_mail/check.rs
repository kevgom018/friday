//! `fridayd check-mail`: whether Friday can read an account in the Mail app, in numbers and nothing else. It goes the
//! same way as a real question, except that macOS asks on behalf of the terminal.

use std::fmt::Write;

use anyhow::{Context, Result};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::*;

#[derive(Deserialize)]
struct Nested {
    nested: usize,
    listed: usize,
}

/// Without a `number`, lists the accounts by theirs. With a `word`, looks for it too.
pub async fn check(settings: &MailAppSettings, number: Option<usize>, word: Option<&str>) -> Result<String> {
    let began = Instant::now();
    let reader = |account: Option<&str>| reader(credential(settings, account)?);
    let all: Vec<MailAccountItem> = serde_json::from_value(reader(None)?.call(MAIL_ACCOUNTS, &json!({})).await?)?;
    let mut said = String::new();
    let Some(number) = number else {
        for (index, account) in all.iter().enumerate() {
            let guess = if account.kind == "unknown" {
                "probably Exchange"
            } else {
                "another kind"
            };
            writeln!(said, "account {}: {guess}", index + 1)?;
        }
        return Ok(said + "Now with its number: check-mail NUMBER [WORD]");
    };
    let account = number.checked_sub(1).and_then(|index| all.get(index));
    let account = account.context("there's no account with that number")?;
    let mail = reader(Some(&account.id))?;
    writeln!(said, "listing the accounts: {:.1} s", began.elapsed().as_secs_f32())?;

    let nested: (Nested, bool) = App::new(settings.test_program.clone())
        .ask_open("nested", std::slice::from_ref(&account.id), Instant::now() + PATIENCE)
        .await?;
    writeln!(
        said,
        "folders inside other folders: {}, of which a search looks in {}",
        nested.0.nested, nested.0.listed
    )?;

    let searches = [
        ("the latest 10", Some(json!({ "most": 10 }))),
        ("the latest 10 again", Some(json!({ "most": 10 }))),
        ("with the word", word.map(|word| json!({ "most": 10, "words": [word] }))),
    ];
    for (what, search) in searches {
        let Some(search) = search else { continue };
        let began = Instant::now();
        let found = mail.call(FIND_MAIL, &search).await?;
        let emails = found["mail"].as_array().map_or(&[][..], Vec::as_slice);
        let with_text = emails.iter().filter(|email| email["text"] != "").count();
        writeln!(
            said,
            "{what}: {} found, {with_text} with text, {:.1} s{}",
            emails.len(),
            began.elapsed().as_secs_f32(),
            if found["stopped_early"] == true {
                ", not everything was looked through"
            } else {
                ""
            }
        )?;
    }

    let unread = json!({ "most": 1, "unread": true });
    let found = mail.call(FIND_MAIL, &unread).await?;
    let id = found["mail"][0]["id"].clone();
    if id == Value::Null {
        return Ok(said + "no unread email: mark one as unread in Mail to check that reading leaves it so");
    }
    let began = Instant::now();
    let email = mail.call(READ_MAIL, &json!({ "id": id })).await?;
    let letters = email["text"].as_str().unwrap_or_default().chars().count();
    writeln!(
        said,
        "reading one unread email: {letters} characters, {:.1} s",
        began.elapsed().as_secs_f32()
    )?;
    // Mail marks one as read a moment after showing it.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let again = mail.call(READ_MAIL, &json!({ "id": id })).await?;
    let still = if again["unread"] == true { "yes" } else { "NO" };
    Ok(said + &format!("still unread afterwards: {still}"))
}
