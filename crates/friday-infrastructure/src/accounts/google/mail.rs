//! Reading mail through Google's server for AI agents, when it's asked for
//! (docs/decisions/0040-reading-gmail-over-mcp.md).
//!
//! It finds conversations, not emails: one is an answer if any of its emails is, and only some of
//! them come with it. So Friday looks again at what can be checked: when each was received, whether
//! it's unread, and who it's from.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, TimeDelta, Utc};
use friday_application::time::start_of;
use friday_domain::Timestamp;
use friday_domain::mail::is_from;
use friday_domain::work::parse_date;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use super::tools::{Refusal, Server, refusal};
use crate::accounts::items::{FoundMailItem, HeldBackItem, MailItem, MailSearch, one_line};
use crate::web::text::plain;

/// Conversations. Google gives 50 at most.
const PER_PAGE: usize = 25;
const MOST_PAGES: usize = 8;
/// Conversations that are read whole in one search, because Google showed only a part.
const MOST_WHOLE: usize = 15;
const AT_ONCE: usize = 5;
/// Not mail that the user received or sent.
const LEFT_ASIDE: &[&str] = &["TRASH", "SPAM", "DRAFT"];

#[derive(Clone)]
pub struct Mail(Arc<Server>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    threads: Vec<Thread>,
    next_page_token: Option<String>,
    omitted_content: Option<Omitted>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Omitted {
    #[serde(default)]
    omitted_reason_counts: Vec<OmittedCount>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OmittedCount {
    #[serde(default)]
    reason: String,
    #[serde(default)]
    omitted_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    id: String,
    /// Of all its emails, also those that didn't come.
    #[serde(default)]
    message_count: usize,
    #[serde(default)]
    messages: Vec<Message>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Message {
    id: String,
    subject: String,
    snippet: String,
    sender: String,
    to_recipients: Vec<String>,
    address_display_names: Vec<Name>,
    date: String,
    /// When Gmail received it. The other can be what the sender's computer said.
    internal_date: String,
    label_ids: Vec<String>,
    plaintext_body: String,
    attachments: Vec<Attachment>,
    view_url: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Name {
    display_name: String,
    email_address: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Attachment {
    filename: String,
}

/// What can be checked in each email. The words can't: only its first ones are here.
struct Wanted {
    since: Option<DateTime<Utc>>,
    /// The first moment that's too late.
    until: Option<DateTime<Utc>>,
    unread: bool,
    from: Option<String>,
}

impl Wanted {
    fn of(search: &MailSearch) -> Result<Self> {
        let since = search.since.as_deref().map(parse_date).transpose()?;
        let until = search.until.as_deref().map(parse_date).transpose()?;
        Ok(Self {
            since: since.map(start_of),
            until: until.map(|day| start_of(day + TimeDelta::days(1))),
            unread: search.unread,
            from: search.from.clone(),
        })
    }

    fn has(&self, message: &Message) -> bool {
        let at = message.at();
        let has_label = |wanted: &str| message.label_ids.iter().any(|label| label == wanted);
        !LEFT_ASIDE.iter().any(|label| has_label(label))
            && self.since.is_none_or(|since| at >= since)
            && self.until.is_none_or(|until| at < until)
            && (!self.unread || has_label("UNREAD"))
            && self
                .from
                .as_deref()
                .is_none_or(|from| is_from(from, &message.person(&message.sender)))
    }
}

impl Message {
    fn at(&self) -> DateTime<Utc> {
        let received = self
            .internal_date
            .parse()
            .ok()
            .and_then(DateTime::from_timestamp_millis);
        let said = || DateTime::parse_from_rfc3339(&self.date).ok().map(|at| at.to_utc());
        received.or_else(said).unwrap_or_default()
    }

    /// `Ana Díaz <ana@upr.edu>`: Google sends the names apart from the addresses.
    fn person(&self, address: &str) -> String {
        let mut names = self.address_display_names.iter();
        let name = names.find(|name| name.email_address.eq_ignore_ascii_case(address));
        let name = name.map(|name| one_line(&name.display_name)).unwrap_or_default();
        match name.is_empty() {
            true => one_line(address),
            false => format!("{name} <{}>", one_line(address)),
        }
    }

    fn item(self, text: String) -> MailItem {
        let to: Vec<_> = self.to_recipients.iter().map(|address| self.person(address)).collect();
        let link = match self.view_url.starts_with("https://mail.google.com/") {
            true => self.view_url.clone(),
            false => format!("https://mail.google.com/mail/u/0/#all/{}", self.id),
        };
        MailItem {
            from: self.person(&self.sender),
            to: to.join(", "),
            subject: one_line(&self.subject),
            at: Timestamp::new(self.at()).to_string(),
            unread: self.label_ids.iter().any(|label| label == "UNREAD"),
            text,
            link: Some(link),
            id: self.id,
        }
    }
}

impl Mail {
    pub fn new(server: Server) -> Self {
        Self(Arc::new(server))
    }

    /// The newest that match, with their first words. If there are words to look for, an email can be
    /// here because another one in its conversation has them.
    pub async fn find(&self, search: &MailSearch) -> Result<FoundMailItem> {
        let wanted = Wanted::of(search)?;
        let mut asked = json!({
            "query": gmail_query(search)?,
            "pageSize": PER_PAGE,
            "view": "THREAD_VIEW_MINIMAL",
        });
        let mut found: Vec<Message> = Vec::new();
        let mut held_back = HeldBackItem::default();
        let mut reasons = BTreeSet::new();
        let mut whole = 0;
        let mut stopped_early = true;
        for _ in 0..MOST_PAGES {
            let page: Page = self.0.call("search_threads", asked.clone()).await?;
            for one in page
                .omitted_content
                .into_iter()
                .flat_map(|all| all.omitted_reason_counts)
            {
                held_back.at_least += one.omitted_count;
                reasons.extend((one.omitted_count > 0).then(|| in_words(&one.reason)));
            }
            let mut skipped = false;
            let mut partial = Vec::new();
            for thread in page.threads {
                let is_partial = thread.message_count > thread.messages.len();
                let mut fitting: Vec<_> = thread.messages.into_iter().filter(|one| wanted.has(one)).collect();
                // Which ones Google showed isn't said. With words to look for, probably those that
                // have them, and the rest of a long conversation would only hide other answers.
                if is_partial && (search.words.is_empty() || fitting.is_empty()) {
                    match whole < MOST_WHOLE {
                        true => partial.push(thread.id),
                        false => skipped = true,
                    }
                    whole += 1;
                }
                found.append(&mut fitting);
            }
            let rest = self.whole(partial).await?;
            found.extend(rest.into_iter().filter(|message| wanted.has(message)));
            // The same email can be in what was shown and in the whole conversation.
            found.sort_by(|one, other| other.at().cmp(&one.at()).then_with(|| one.id.cmp(&other.id)));
            found.dedup_by(|one, other| one.id == other.id);
            // A page can be empty and not be the last.
            let next = page.next_page_token.filter(|token| !token.is_empty());
            let has_enough = found.len() >= search.most;
            if has_enough || next.is_none() {
                stopped_early = skipped && !has_enough;
                break;
            }
            asked["pageToken"] = json!(next);
        }
        found.truncate(search.most);
        held_back.why = reasons.into_iter().map(str::to_string).collect();
        let items = found.into_iter().map(|message| {
            let text = plain(&message.snippet);
            message.item(text)
        });
        Ok(FoundMailItem {
            mail: items.collect(),
            held_back: (held_back.at_least > 0).then_some(held_back),
            stopped_early,
            just_opened: false,
        })
    }

    /// All the emails of these conversations.
    async fn whole(&self, threads: Vec<String>) -> Result<Vec<Message>> {
        let mut waiting = threads.into_iter();
        let mut reading = JoinSet::new();
        let mut messages = Vec::new();
        loop {
            while reading.len() < AT_ONCE
                && let Some(id) = waiting.next()
            {
                let server = self.0.clone();
                reading.spawn(async move {
                    let asked = json!({ "threadId": id, "messageFormat": "MINIMAL" });
                    server.call::<Thread>("get_thread", asked).await
                });
            }
            match reading.join_next().await {
                Some(read) => match read? {
                    Ok(thread) => messages.extend(thread.messages),
                    // Deleted meanwhile, or held back: what the search showed is what there is.
                    Err(err) if matches!(refusal(&err), Some(Refusal::NotThere | Refusal::NeedsYou(_))) => {}
                    Err(err) => return Err(err),
                },
                None => return Ok(messages),
            }
        }
    }

    /// One email with all its text.
    pub async fn read(&self, id: &str) -> Result<MailItem> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("`id` must be the id of an email that search_mail found");
        }
        let asked = json!({ "messageId": id, "messageFormat": "PLAIN_TEXT" });
        let read = self.0.call::<Message>("get_message", asked).await;
        let mut message = read.map_err(|err| match refusal(&err) {
            Some(Refusal::NeedsYou(_)) => {
                anyhow!("Google doesn't let programs like Friday read that email; the user can open it in Gmail")
            }
            _ => err,
        })?;
        // An answer without one would be about nothing.
        if message.id != id {
            bail!("Gmail's answer wasn't what Friday expected");
        }
        let mut text = std::mem::take(&mut message.plaintext_body).trim().to_string();
        let names = message.attachments.iter().map(|one| one_line(&one.filename));
        let attached: Vec<_> = names.filter(|name| !name.is_empty()).collect();
        if !attached.is_empty() {
            text.push_str(&format!("\n\n(Attached, not read: {})", attached.join(", ")));
        }
        Ok(message.item(text))
    }
}

/// In Gmail's search language. The words are only words already, and quoted they stay that way.
fn gmail_query(search: &MailSearch) -> Result<Value> {
    let mut parts: Vec<String> = search.words.iter().map(|word| format!("\"{word}\"")).collect();
    if let Some(from) = &search.from {
        parts.push(format!("from:\"{from}\""));
    }
    if search.unread {
        parts.push("is:unread".into());
    }
    // Google takes whole days, and doesn't say in which time zone. A day more on each side has all
    // of them, and then Friday looks at the times.
    let day = |text: &str, more: i64| anyhow::Ok((parse_date(text)? + TimeDelta::days(more)).format("%Y/%m/%d"));
    if let Some(since) = &search.since {
        parts.push(format!("after:{}", day(since, -1)?));
    }
    if let Some(until) = &search.until {
        parts.push(format!("before:{}", day(until, 2)?));
    }
    Ok(json!(parts.join(" ")))
}

/// Why Google left something out. Its own words aren't passed on.
fn in_words(reason: &str) -> &'static str {
    match reason {
        "SPAM" => "spam",
        "CONFIDENTIAL" => "confidential",
        "ENCRYPTED" => "encrypted",
        "SUSPICIOUS_SENDER" => "a suspicious sender",
        "SUSPICIOUS_CONTENT" => "suspicious content",
        "PROMPT_INJECTION_SUSPECTED" => "text that seems written to trick an assistant",
        "DATA_PROTECTION_POLICY" => "a rule of your school or company",
        _ => "no reason given",
    }
}
