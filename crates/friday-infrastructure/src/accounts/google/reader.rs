//! What Friday reads from Google: the events in the user's calendars, and mail when it's asked for.

use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use friday_application::imports;
use friday_application::time::start_of;
use friday_domain::Timestamp;
use friday_domain::work::{ImportWindow, parse_date};
use serde::Deserialize;
use serde_json::Value;
use tokio::task::JoinSet;

use super::client::client;
use crate::accounts::api::{Api, NotThere};
use crate::accounts::from_base64;
use crate::accounts::items::{EventItem, Items, LONGEST_DESCRIPTION, MOST_EVENTS, MailItem, MailSearch, one_line};
use crate::accounts::serve::{FIND_MAIL, IMPORT, READ_MAIL, Reader, window};
use crate::web::text::{decode, plain};

const EVENTS_PER_PAGE: &str = "2500";
const MOST_PAGES: usize = 10;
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
    calendar: String,
    mail: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Calendars {
    #[serde(default)]
    items: Vec<Calendar>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Calendar {
    id: String,
    #[serde(default)]
    primary: bool,
    /// Shown in Google Calendar.
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    access_role: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Events {
    #[serde(default)]
    items: Vec<Event>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    id: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    location: String,
    html_link: Option<String>,
    start: Option<When>,
    end: Option<When>,
    #[serde(default)]
    event_type: String,
    /// `transparent` for events that are shown as free. Usually left out.
    #[serde(default)]
    transparency: String,
    #[serde(default)]
    attendees: Vec<Attendee>,
}

/// One or the other.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct When {
    date: Option<String>,
    date_time: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attendee {
    #[serde(default, rename = "self")]
    is_user: bool,
    #[serde(default)]
    response_status: String,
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
            client: Arc::new(client(credential.token)?),
            calendar: credential.calendar,
            mail: credential.mail,
        })
    }

    /// The calendars the user keeps visible, their own first.
    async fn calendars(&self) -> Result<Vec<Calendar>> {
        let address = format!("{}/users/me/calendarList", self.calendar);
        let mut all = Vec::new();
        let mut next = String::new();
        for _ in 0..MOST_PAGES {
            let mut query = vec![
                ("maxResults", "250"),
                ("fields", "nextPageToken,items(id,primary,selected,accessRole)"),
            ];
            if !next.is_empty() {
                query.push(("pageToken", &next));
            }
            let page: Calendars = self.client.get(&address, &query).await?;
            all.extend(page.items);
            match page.next_page_token {
                Some(token) => next = token,
                None => break,
            }
        }
        // Some only say when the user is busy, not with what.
        all.retain(|calendar| (calendar.selected || calendar.primary) && calendar.access_role != "freeBusyReader");
        all.sort_by_key(|calendar| !calendar.primary);
        Ok(all)
    }

    /// Everything in the window, from every visible calendar. Google writes out each occurrence of
    /// a repeating event, with its own changes.
    async fn import(&self, window: ImportWindow) -> Result<Items> {
        let days = imports::days(window)?;
        let instant = |at: DateTime<Utc>| at.to_rfc3339_opts(SecondsFormat::Secs, true);
        let (from, to) = (instant(days.start()), instant(days.end()));
        let mut items = Items {
            events_complete: true,
            ..Items::default()
        };
        for calendar in self.calendars().await? {
            let mut address = url::Url::parse(&self.calendar)?;
            if let Ok(mut path) = address.path_segments_mut() {
                path.extend(["calendars", &calendar.id, "events"]);
            }
            let mut next: Option<String> = None;
            for page_number in 1.. {
                let mut query = vec![
                    ("timeMin", from.as_str()),
                    ("timeMax", to.as_str()),
                    ("singleEvents", "true"),
                    ("maxResults", EVENTS_PER_PAGE),
                    (
                        "fields",
                        "nextPageToken,items(id,status,summary,description,location,htmlLink,start,end,eventType,\
                         transparency,\
                         attendees(self,responseStatus))",
                    ),
                ];
                if let Some(token) = &next {
                    query.push(("pageToken", token));
                }
                let page: Events = match self.client.get(address.as_str(), &query).await {
                    Ok(page) => page,
                    // One that was shared and no longer is shouldn't keep the others from arriving.
                    Err(err) if err.is::<NotThere>() => {
                        items.events_complete = false;
                        break;
                    }
                    Err(err) => return Err(err),
                };
                items.events.extend(page.items.into_iter().filter_map(Event::item));
                next = page.next_page_token;
                if next.is_none() {
                    break;
                }
                if page_number == MOST_PAGES {
                    items.events_complete = false;
                    break;
                }
            }
        }
        if items.events.len() > MOST_EVENTS {
            items.events.truncate(MOST_EVENTS);
            items.events_complete = false;
        }
        Ok(items)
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

impl Event {
    /// `None` for what isn't in the user's day: cancelled, declined, or only saying where they work.
    fn item(self) -> Option<EventItem> {
        let declined = |attendee: &Attendee| attendee.is_user && attendee.response_status == "declined";
        if self.status == "cancelled" || self.event_type == "workingLocation" || self.attendees.iter().any(declined) {
            return None;
        }
        let (start, end) = (self.start?, self.end?);
        let title = one_line(&self.summary);
        Some(EventItem {
            external_id: format!("event:{}", self.id),
            title: if title.is_empty() { "(no title)".into() } else { title },
            all_day: start.date.is_some(),
            start: start.date.or(start.date_time)?,
            end: end.date.or(end.date_time)?,
            location: Some(one_line(&self.location)),
            description: Some(plain(&self.description).chars().take(LONGEST_DESCRIPTION).collect()),
            link: self.html_link,
            free: self.transparency == "transparent" || self.event_type == "birthday",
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
            IMPORT => serde_json::to_value(self.import(window(input)?).await?)?,
            FIND_MAIL => {
                let search = serde_json::from_value(input.clone())?;
                serde_json::to_value(self.find(&search).await?)?
            }
            READ_MAIL => serde_json::to_value(self.message(text("id"), true).await?)?,
            _ => bail!("there is no such tool"),
        })
    }
}
