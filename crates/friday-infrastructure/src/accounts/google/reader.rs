//! What Friday reads from Google: the events in the user's calendars ([`super::events`]), and mail when
//! it's asked for.

use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{DateTime, TimeDelta};
use friday_application::time::start_of;
use friday_domain::Timestamp;
use friday_domain::integrations::Account;
use friday_domain::work::parse_date;
use serde::Deserialize;
use serde_json::Value;
use tokio::task::JoinSet;

use super::client::client;
use super::events::{self, Calendars};
use super::tools::Server;
use crate::accounts::api::{Api, NotThere};
use crate::accounts::from_base64;
use crate::accounts::items::{MailItem, MailSearch, MissingItem, one_line};
use crate::accounts::serve::{FIND_MAIL, IMPORT, LOOK_FOR, READ_MAIL, Reader, window};
use crate::web::text::{decode, plain};

const AT_ONCE: usize = 5;
/// Emails nest their parts, usually two or three deep.
const DEEPEST_PART: usize = 20;

#[derive(Deserialize)]
struct Credential {
    token: String,
    calendar: String,
    mail: String,
}

#[derive(Clone)]
pub struct GoogleReader {
    client: Arc<Api>,
    calendars: Calendars,
    mail: String,
}

#[derive(Deserialize)]
struct Messages {
    #[serde(default)]
    messages: Vec<MessageId>,
}

#[derive(Deserialize)]
struct MessageId {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    #[serde(default)]
    label_ids: Vec<String>,
    #[serde(default)]
    snippet: String,
    #[serde(default)]
    internal_date: String,
    #[serde(default)]
    payload: Part,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Part {
    mime_type: String,
    filename: String,
    headers: Vec<Header>,
    body: Body,
    parts: Vec<Part>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Body {
    data: String,
}

#[derive(Deserialize)]
struct Header {
    name: String,
    value: String,
}

impl GoogleReader {
    pub fn new(credential: Value) -> Result<Self> {
        let credential: Credential =
            serde_json::from_value(credential).map_err(|_| anyhow!("started without a credential"))?;
        Ok(Self {
            calendars: Calendars::new(Server {
                address: credential.calendar,
                token: credential.token.clone(),
                product: "Google Calendar",
                purpose: Account::Google.into(),
            }),
            client: Arc::new(client(credential.token)?),
            mail: credential.mail,
        })
    }

    async fn find(&self, search: &MailSearch) -> Result<Vec<MailItem>> {
        let address = format!("{}/users/me/messages", self.mail);
        let most = search.most.to_string();
        let query = gmail_query(search)?;
        let found: Messages = self
            .client
            .get(&address, &[("q", &query), ("maxResults", &most)])
            .await?;
        let mut waiting = found.messages.into_iter();
        let mut reading = JoinSet::new();
        let mut mail = Vec::new();
        loop {
            while reading.len() < AT_ONCE
                && let Some(message) = waiting.next()
            {
                let reader = self.clone();
                reading.spawn(async move { reader.message(&message.id, false).await });
            }
            match reading.join_next().await {
                Some(read) => match read? {
                    Ok(email) => mail.push(email),
                    // Deleted meanwhile.
                    Err(err) if err.is::<NotThere>() => {}
                    Err(err) => return Err(err),
                },
                None => return Ok(mail),
            }
        }
    }

    async fn message(&self, id: &str, whole: bool) -> Result<MailItem> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("`id` must be the id of an email that search_mail found");
        }
        let address = format!("{}/users/me/messages/{id}", self.mail);
        let query: &[(&str, &str)] = match whole {
            true => &[("format", "full")],
            false => &[
                ("format", "metadata"),
                ("metadataHeaders", "From"),
                ("metadataHeaders", "To"),
                ("metadataHeaders", "Subject"),
            ],
        };
        let message: Message = self.client.get(&address, query).await?;
        let header = |wanted: &str| {
            let mut headers = message.payload.headers.iter();
            let found = headers.find(|header| header.name.eq_ignore_ascii_case(wanted));
            found.map(|header| one_line(&header.value)).unwrap_or_default()
        };
        let at = message
            .internal_date
            .parse()
            .ok()
            .and_then(DateTime::from_timestamp_millis);
        Ok(MailItem {
            from: header("From"),
            to: header("To"),
            subject: header("Subject"),
            at: Timestamp::new(at.unwrap_or_default()).to_string(),
            unread: message.label_ids.iter().any(|label| label == "UNREAD"),
            text: match whole {
                true => text_of(&message.payload),
                false => plain(&message.snippet),
            },
            link: Some(format!("https://mail.google.com/mail/u/0/#all/{}", message.id)),
            id: message.id,
        })
    }
}

/// In Gmail's search language. The words are only words already, and quoted they stay that way.
fn gmail_query(search: &MailSearch) -> Result<String> {
    let mut parts: Vec<String> = search.words.iter().map(|word| format!("\"{word}\"")).collect();
    if let Some(from) = &search.from {
        parts.push(format!("from:\"{from}\""));
    }
    if search.unread {
        parts.push("is:unread".into());
    }
    // As seconds: Gmail takes a date to mean midnight in California.
    if let Some(since) = &search.since {
        parts.push(format!("after:{}", start_of(parse_date(since)?).timestamp()));
    }
    if let Some(until) = &search.until {
        let after = start_of(parse_date(until)? + TimeDelta::days(1));
        parts.push(format!("before:{}", after.timestamp()));
    }
    Ok(parts.join(" "))
}

/// The words of an email: its plain version if it has one, and the names of what's attached.
fn text_of(whole: &Part) -> String {
    let (mut plain_text, mut html, mut attached) = (Vec::new(), Vec::new(), Vec::new());
    let mut waiting = vec![(whole, 0)];
    while let Some((part, depth)) = waiting.pop() {
        if !part.filename.is_empty() {
            attached.push(one_line(&part.filename));
        } else if part.mime_type == "text/plain" {
            plain_text.push(words_of(part));
        } else if part.mime_type == "text/html" {
            html.push(plain(&words_of(part)));
        }
        if depth < DEEPEST_PART {
            waiting.extend(part.parts.iter().rev().map(|part| (part, depth + 1)));
        }
    }
    let joined = |parts: Vec<String>| parts.join("\n\n").trim().to_string();
    let mut text = joined(plain_text);
    if text.is_empty() {
        text = joined(html);
    }
    if !attached.is_empty() {
        text.push_str(&format!("\n\n(Attached, not read: {})", attached.join(", ")));
    }
    text
}

fn words_of(part: &Part) -> String {
    let bytes = from_base64(&part.body.data).unwrap_or_default();
    let kind = part
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case("content-type"));
    let kind = kind.map(|header| header.value.to_ascii_lowercase()).unwrap_or_default();
    let charset = kind.split("charset=").nth(1).and_then(|rest| rest.split(';').next());
    decode(&bytes, charset.map(|name| name.trim().trim_matches('"')))
}

#[async_trait]
impl Reader for GoogleReader {
    /// None: calendars are copied to the schedule, and Friday's own tools read the mail.
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)> {
        Vec::new()
    }

    async fn call(&self, tool: &str, input: &Value) -> Result<Value> {
        let text = |field: &str| input[field].as_str().unwrap_or_default();
        Ok(match tool {
            IMPORT => {
                let found = self.calendars.import(window(input)?, events::chosen(input)?);
                serde_json::to_value(found.await?)?
            }
            LOOK_FOR => {
                let missing: Vec<MissingItem> = serde_json::from_value(input["events"].clone())?;
                let calendars = events::chosen(input)?.unwrap_or_default();
                serde_json::to_value(self.calendars.look_for(&missing, &calendars).await?)?
            }
            FIND_MAIL => {
                let search = serde_json::from_value(input.clone())?;
                serde_json::to_value(self.find(&search).await?)?
            }
            READ_MAIL => serde_json::to_value(self.message(text("id"), true).await?)?,
            _ => bail!("there is no such tool"),
        })
    }
}
