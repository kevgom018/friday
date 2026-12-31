//! The calendar and the mail, from Microsoft Graph.

use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use friday_application::imports;
use friday_application::time::start_of;
use friday_domain::Timestamp;
use friday_domain::integrations::Account;
use friday_domain::work::{ImportWindow, parse_date};
use reqwest::StatusCode;
use reqwest::header::HeaderName;
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::accounts::api::Api;
use crate::accounts::how_to_sign_in;
use crate::accounts::items::{
    EventItem, FoundMailItem, Items, LONGEST_DESCRIPTION, MOST_EVENTS, MailItem, MailSearch, one_line,
};
use crate::accounts::serve::{FIND_MAIL, IMPORT, READ_MAIL, Reader, window};
use crate::web::text::plain;

const EVENTS_PER_PAGE: &str = "500";
const MOST_PAGES: usize = 10;
/// A search can't ask for the unread ones or for exact times, so more are read, and then chosen.
const MOST_SEARCHED: &str = "100";

pub struct GraphReader {
    api: Arc<Api>,
    graph: String,
}

#[derive(Deserialize)]
struct Page<T> {
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink")]
    next: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    id: String,
    /// Microsoft sends `null` for what's empty.
    subject: Option<String>,
    body_preview: Option<String>,
    start: When,
    end: When,
    #[serde(default)]
    is_all_day: bool,
    #[serde(default)]
    is_cancelled: bool,
    /// `free`, `tentative`, `busy`, `oof`, `workingElsewhere` or `unknown`.
    show_as: Option<String>,
    location: Option<Location>,
    response_status: Option<Response>,
    web_link: Option<String>,
}

/// In UTC, as Graph sends it unless it's asked for another zone.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct When {
    date_time: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct Response {
    response: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    id: String,
    subject: Option<String>,
    from: Option<Person>,
    #[serde(default)]
    to_recipients: Vec<Person>,
    received_date_time: Option<DateTime<Utc>>,
    #[serde(default)]
    is_read: bool,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    has_attachments: bool,
    body_preview: Option<String>,
    body: Option<Body>,
    web_link: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    email_address: Option<EmailAddress>,
}

#[derive(Deserialize)]
struct EmailAddress {
    name: Option<String>,
    address: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Body {
    #[serde(default)]
    content_type: String,
    #[serde(default)]
    content: String,
}

impl Person {
    fn shown(&self) -> String {
        let Some(EmailAddress { name, address }) = &self.email_address else {
            return String::new();
        };
        let address = one_line(address.as_deref().unwrap_or_default());
        match name.as_deref().map(one_line) {
            Some(name) if !name.is_empty() && name != address => format!("{name} <{address}>"),
            _ => address,
        }
    }
}

fn explain(status: StatusCode, error: &Value) -> Option<anyhow::Error> {
    match (status, error["code"].as_str()) {
        (_, Some("MailboxNotEnabledForRESTAPI" | "MailboxNotSupportedForRESTAPI")) => Some(anyhow!(
            "that Microsoft account has no Outlook mailbox; sign in with your university one"
        )),
        (StatusCode::FORBIDDEN, _) => Some(anyhow!(
            "Microsoft says that Friday isn't allowed to read this; {}. If it happens again, your university \
             may not allow it: connect with a calendar link instead",
            how_to_sign_in(Account::Outlook)
        )),
        _ => None,
    }
}

impl GraphReader {
    pub fn new(token: String, graph: String) -> Result<Self> {
        // Ids that don't change when something is moved to another folder, and bodies without HTML.
        let headers = [(
            HeaderName::from_static("prefer"),
            r#"IdType="ImmutableId", outlook.body-content-type="text""#,
        )];
        Ok(Self {
            api: Arc::new(Api::new(Account::Outlook, "Microsoft", token, &headers, explain)?),
            graph,
        })
    }

    /// The user's own calendar in the window. Microsoft writes out each occurrence of a repeating
    /// event, with its own changes.
    async fn import(&self, window: ImportWindow) -> Result<Items> {
        let days = imports::days(window)?;
        let (from, to) = (instant(days.start()), instant(days.end()));
        let address = format!("{}/me/calendar/calendarView", self.graph);
        let query = [
            ("startDateTime", from.as_str()),
            ("endDateTime", to.as_str()),
            ("$top", EVENTS_PER_PAGE),
            (
                "$select",
                "id,subject,bodyPreview,start,end,isAllDay,isCancelled,showAs,location,responseStatus,webLink",
            ),
        ];
        let mut items = Items::default();
        let mut page: Page<Event> = self.api.get(&address, &query).await?;
        for page_number in 1.. {
            items.events.extend(page.value.into_iter().filter_map(Event::item));
            let Some(next) = page.next else {
                items.events_complete = true;
                break;
            };
            // It's a whole address, and the token goes with the request.
            if !next.starts_with(&format!("{}/", self.graph)) {
                bail!("Microsoft's answer wasn't what Friday expected");
            }
            if page_number == MOST_PAGES {
                break;
            }
            page = self.api.get(&next, &[]).await?;
        }
        if items.events.len() > MOST_EVENTS {
            items.events.truncate(MOST_EVENTS);
            items.events_complete = false;
        }
        Ok(items)
    }

    async fn find(&self, search: &MailSearch) -> Result<FoundMailItem> {
        let since = search.since.as_deref().map(parse_date).transpose()?.map(start_of);
        let until = search.until.as_deref().map(parse_date).transpose()?;
        let until = until.map(|day| start_of(day + TimeDelta::days(1)));
        let address = format!("{}/me/messages", self.graph);
        let mut query = vec![(
            "$select",
            "id,subject,from,toRecipients,receivedDateTime,isRead,isDraft,bodyPreview,webLink".to_string(),
        )];
        if search.words.is_empty() && search.from.is_none() {
            // Graph wants what it sorts by to come first among the conditions.
            let mut wanted = vec![format!(
                "receivedDateTime ge {}",
                instant(since.unwrap_or(DateTime::UNIX_EPOCH))
            )];
            wanted.extend(until.map(|until| format!("receivedDateTime lt {}", instant(until))));
            wanted.push("isDraft eq false".into());
            if search.unread {
                wanted.push("isRead eq false".into());
            }
            query.push(("$filter", wanted.join(" and ")));
            query.push(("$orderby", "receivedDateTime desc".into()));
            query.push(("$top", search.most.to_string()));
        } else {
            query.push(("$search", format!("\"{}\"", outlook_query(search, since, until))));
            query.push(("$top", MOST_SEARCHED.into()));
        }
        let query: Vec<_> = query.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let found: Page<Message> = self.api.get(&address, &query).await?;
        let is_wanted = |message: &Message| {
            let at = message.received_date_time.unwrap_or_default();
            !message.is_draft
                && !(search.unread && message.is_read)
                && since.is_none_or(|since| at >= since)
                && until.is_none_or(|until| at < until)
        };
        let found = found.value.into_iter().filter(is_wanted).take(search.most);
        Ok(FoundMailItem {
            mail: found.map(Message::item).collect(),
            ..Default::default()
        })
    }

    async fn message(&self, id: &str) -> Result<MailItem> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '=');
        if id.is_empty() || !id.chars().all(allowed) {
            bail!("`id` must be the id of an email that search_mail found");
        }
        let address = Url::parse(&format!("{}/me/messages/{id}", self.graph))?;
        let fields = "id,subject,from,toRecipients,receivedDateTime,isRead,hasAttachments,body,webLink";
        let message: Message = self.api.get(address.as_str(), &[("$select", fields)]).await?;
        Ok(message.item())
    }
}

fn instant(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// In Outlook's search language. Its commands (`OR`, `NOT`) are in capitals, and the words have
/// nothing but letters, digits and `@._-+`.
fn outlook_query(search: &MailSearch, since: Option<DateTime<Utc>>, until: Option<DateTime<Utc>>) -> String {
    let mut parts: Vec<String> = search.words.iter().map(|word| word.to_lowercase()).collect();
    if let Some(from) = &search.from {
        parts.extend(
            from.split_whitespace()
                .map(|word| format!("from:{}", word.to_lowercase())),
        );
    }
    // It isn't said in which time zone these are, so a day more on each side. What's too much is
    // left out afterwards.
    let day = |at: DateTime<Utc>, more: i64| (at + TimeDelta::days(more)).format("%m/%d/%Y").to_string();
    parts.extend(since.map(|since| format!("received>={}", day(since, -1))));
    parts.extend(until.map(|until| format!("received<={}", day(until, 1))));
    parts.join(" AND ")
}

impl Event {
    /// `None` for what isn't in the user's day: cancelled or declined.
    fn item(self) -> Option<EventItem> {
        let response = self.response_status.and_then(|status| status.response);
        if self.is_cancelled || response.as_deref() == Some("declined") {
            return None;
        }
        let when = |when: When| match self.is_all_day {
            true => when.date_time.chars().take(10).collect(),
            false => format!("{}Z", when.date_time.trim_end_matches('Z')),
        };
        let title = one_line(&self.subject.unwrap_or_default());
        let location = self.location.and_then(|location| location.display_name);
        let description = plain(&self.body_preview.unwrap_or_default());
        Some(EventItem {
            external_id: format!("event:{}", self.id),
            title: if title.is_empty() { "(no title)".into() } else { title },
            all_day: self.is_all_day,
            start: when(self.start),
            end: when(self.end),
            location: location.map(|name| one_line(&name)),
            description: Some(description.chars().take(LONGEST_DESCRIPTION).collect()),
            link: self.web_link,
            free: matches!(self.show_as.as_deref(), Some("free" | "workingElsewhere")),
            calendar: None,
        })
    }
}

impl Message {
    fn item(self) -> MailItem {
        let mut text = match self.body {
            Some(body) if body.content_type.eq_ignore_ascii_case("html") => plain(&body.content),
            Some(body) => body.content.trim().to_string(),
            None => one_line(&self.body_preview.unwrap_or_default()),
        };
        if self.has_attachments {
            text.push_str("\n\n(It has attachments, which weren't read.)");
        }
        let to: Vec<_> = self.to_recipients.iter().map(Person::shown).collect();
        MailItem {
            from: self.from.as_ref().map(Person::shown).unwrap_or_default(),
            to: to.join(", "),
            subject: one_line(&self.subject.unwrap_or_default()),
            at: Timestamp::new(self.received_date_time.unwrap_or_default()).to_string(),
            unread: !self.is_read,
            text,
            link: self.web_link,
            id: self.id,
        }
    }
}

#[async_trait]
impl Reader for GraphReader {
    /// None: the calendar is copied to the schedule, and Friday's own tools read the mail.
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)> {
        Vec::new()
    }

    async fn call(&self, tool: &str, input: &Value) -> Result<Value> {
        Ok(match tool {
            IMPORT => serde_json::to_value(self.import(window(input)?).await?)?,
            FIND_MAIL => {
                let search = serde_json::from_value(input.clone())?;
                serde_json::to_value(self.find(&search).await?)?
            }
            READ_MAIL => {
                let id = input["id"].as_str().unwrap_or_default();
                serde_json::to_value(self.message(id).await?)?
            }
            _ => bail!("there is no such tool"),
        })
    }
}
