//! Mail through Apple's Mail app (docs/decisions/0046-mail-through-the-mac.md), for accounts that Friday can't
//! reach in any other way. Mail does the signing in and the syncing; Friday asks it, by Apple events, for what
//! it has. She only reads, and only the one account that the user chose.

mod app;
mod check;
mod search;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use friday_application::time::parse_local_datetime;
use friday_domain::Timestamp;
use friday_domain::mail::Email;
use friday_domain::settings::MailAppSettings;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::items::{Items, MailItem, MailSearch, one_line};
use super::serve::{FIND_MAIL, IMPORT, MAIL_ACCOUNTS, READ_MAIL, Reader};
use app::App;

pub use check::check;

/// For one question from Friday, opening Mail included. Shorter than she waits for an answer, so that
/// she hears what's wrong.
const PATIENCE: Duration = Duration::from_secs(50);
/// For the list of accounts: the first time, macOS asks the user, who may be elsewhere.
pub const PATIENCE_FOR_THE_USER: Duration = Duration::from_secs(120);
/// One more than an [`Email`] keeps, so that it says when it was cut.
const LONGEST_TEXT: usize = 20_001;

/// Whether this computer can have it.
pub fn is_here(settings: &MailAppSettings) -> bool {
    cfg!(target_os = "macos") || settings.test_program.is_some()
}

/// An account as Mail lists it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MailAccountItem {
    pub id: String,
    pub name: String,
    /// `unknown`, which is what Mail says of Exchange, or `other`.
    pub kind: String,
}

/// What the server gets from the daemon. Nothing in it is a secret. Without an `account`, it can only list them.
#[derive(Serialize, Deserialize)]
struct Given {
    account: Option<String>,
    test_program: Option<String>,
}

pub(super) fn credential(settings: &MailAppSettings, account: Option<&str>) -> Result<Value> {
    if !is_here(settings) {
        bail!("only a Mac has the Mail app");
    }
    Ok(serde_json::to_value(Given {
        account: account.map(str::to_string),
        test_program: settings.test_program.clone(),
    })?)
}

pub(super) fn reader(credential: Value) -> Result<Arc<dyn Reader>> {
    let given: Given = serde_json::from_value(credential).map_err(|_| anyhow!("started without an account"))?;
    Ok(Arc::new(MailAppReader {
        app: App::new(given.test_program),
        account: given.account,
    }))
}

struct MailAppReader {
    app: App,
    account: Option<String>,
}

/// One email, as the script answers.
#[derive(Deserialize)]
struct Letter {
    id: i64,
    from: Option<String>,
    to: Option<String>,
    subject: Option<String>,
    date: String,
    is_read: bool,
    text: Option<String>,
    attachments: usize,
}

impl MailAppReader {
    fn account(&self) -> Result<&str> {
        self.account.as_deref().context("no account was chosen")
    }

    async fn read(&self, id: &str) -> Result<MailItem> {
        let parts = id
            .split_once(':')
            .and_then(|(id, folder)| Some((id.parse::<i64>().ok()?, folder)));
        let Some((number, folder)) = parts else {
            bail!("`id` must be the id of an email that search_mail found");
        };
        let args = [
            self.account()?.to_string(),
            LONGEST_TEXT.to_string(),
            number.to_string(),
            folder.to_string(),
        ];
        let (letter, _) = self
            .app
            .ask_open::<Letter>("read", &args, Instant::now() + PATIENCE)
            .await?;
        if letter.id != number {
            bail!("Mail gave another email than the one that was asked for");
        }
        let mut text = letter.text.unwrap_or_default();
        if letter.attachments > 0 {
            text.push_str("\n\n(It has attachments, which weren't read.)");
        }
        let item = MailItem {
            id: id.to_string(),
            from: letter.from.unwrap_or_default(),
            to: letter.to.unwrap_or_default(),
            subject: letter.subject.unwrap_or_default(),
            at: letter.date,
            unread: !letter.is_read,
            text,
            link: None,
        };
        without_sign_ins(item)
    }
}

/// As the daemon gets it. What signs in to accounts is hidden here already, where there's the whole text to judge
/// it by. The daemon does it again, as with every account.
fn without_sign_ins(mut item: MailItem) -> Result<MailItem> {
    item.at = Timestamp::new(parse_local_datetime(&item.at)?).to_string();
    item.subject = one_line(&item.subject);
    item.from = one_line(&item.from);
    // Where a picture or a file was.
    item.text = item.text.replace('\u{fffc}', "").trim().to_string();
    let email = Email::new(item.clone().received()?);
    item.subject = email.subject.clone();
    item.text = email.text.clone();
    Ok(item)
}

#[async_trait]
impl Reader for MailAppReader {
    /// None: Friday's own tools read the mail.
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)> {
        Vec::new()
    }

    async fn call(&self, tool: &str, input: &Value) -> Result<Value> {
        Ok(match tool {
            MAIL_ACCOUNTS => {
                let until = Instant::now() + PATIENCE_FOR_THE_USER;
                let (accounts, _) = self
                    .app
                    .ask_open::<Vec<MailAccountItem>>("accounts", &[], until)
                    .await?;
                json!(accounts)
            }
            // There's nothing to copy, but the user wants to know whether it works.
            IMPORT => {
                let args = [self.account()?.to_string()];
                self.app
                    .ask_open::<Value>("check", &args, Instant::now() + PATIENCE)
                    .await?;
                serde_json::to_value(Items::default())?
            }
            FIND_MAIL => {
                let search: MailSearch = serde_json::from_value(input.clone())?;
                let until = Instant::now() + PATIENCE;
                serde_json::to_value(search::find(&self.app, self.account()?, &search, until).await?)?
            }
            READ_MAIL => serde_json::to_value(self.read(input["id"].as_str().unwrap_or_default()).await?)?,
            _ => bail!("there is no such tool"),
        })
    }
}

#[cfg(test)]
mod tests;
