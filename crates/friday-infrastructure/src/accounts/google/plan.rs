//! Writing the plan to the user's own "Friday" calendar, through Google's server for AI agents
//! (docs/decisions/0033-the-plan-in-google-calendar.md). It speaks MCP over HTTP: one request for
//! each call, and no session.
//!
//! Google may want a person to confirm something. Friday never answers that for the user: she uses
//! the address for programs that can't be asked, and what Google still wants confirmed isn't done.

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use friday_application::ports::PlanCalendar;
use friday_domain::planning::{
    Entry, Seen, Watch, Write, WriteKind, copied_block, copy_note, is_retired_title, retired_title,
};
use friday_domain::schedule::TimeSpan;
use reqwest::StatusCode;
use reqwest::redirect::Policy;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{Addresses, service_to_write};
use crate::accounts::api::{answer, http, too_often};
use crate::accounts::oauth::{Access, SavedSignIn};
use crate::accounts::{Accounts, Purpose, how_to_sign_in};

/// The calendar that the user makes for this.
const NAME: &str = "Friday";
/// Calendars that people make have ids that end like this. The one that an account comes with
/// doesn't.
const MADE_BY_HAND: &str = "@group.calendar.google.com";
const PROTOCOL: &str = "2026-07-28";
const METHOD: &str = "tools/call";
const PER_PAGE: u32 = 250;
const MOST_PAGES: usize = 20;
const LARGEST_ANSWER: usize = 10 * 1024 * 1024;
/// The error of a call that a person has to confirm, for a program that can't ask them.
const NEEDS_CONFIRMATION: i64 = -32021;
const TIME_TO_SPARE: TimeDelta = TimeDelta::minutes(2);

/// Times without an offset, as Google wants them, with the zone next to them.
const LOCAL: &str = "%Y-%m-%dT%H:%M:%S";
const ZONE: &str = "UTC";

pub struct GooglePlan {
    accounts: Accounts,
    access: Mutex<Option<Access>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Calendars {
    #[serde(default)]
    calendars: Vec<Calendar>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Calendar {
    id: String,
    #[serde(default)]
    summary: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Events {
    #[serde(default)]
    events: Vec<Event>,
    /// What the user can do with the calendar.
    #[serde(default)]
    access_role: String,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Event {
    id: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    description: String,
    start: Option<When>,
    end: Option<When>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct When {
    date_time: Option<String>,
    time_zone: Option<String>,
}

impl When {
    /// `None` for a whole day.
    fn instant(&self) -> Result<Option<DateTime<Utc>>> {
        let Some(text) = &self.date_time else { return Ok(None) };
        if let Ok(at) = DateTime::parse_from_rfc3339(text) {
            return Ok(Some(at.to_utc()));
        }
        // Only in the zone that was asked for.
        let at = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f");
        match (at, self.time_zone.as_deref()) {
            (Ok(at), None | Some(ZONE)) => Ok(Some(at.and_utc())),
            _ => bail!("Google's answer has a time that Friday can't read"),
        }
    }
}

impl Event {
    fn is_deleted(&self) -> bool {
        self.status == "cancelled"
    }

    fn entry(self) -> Result<Entry> {
        let instant = |when: &Option<When>| when.as_ref().map_or(Ok(None), When::instant);
        let span = instant(&self.start)?.zip(instant(&self.end)?);
        Ok(Entry {
            block: copied_block(&self.description),
            retired: is_retired_title(&self.summary),
            span: span.and_then(|(start, end)| TimeSpan::new(start, end).ok()),
            id: self.id,
        })
    }
}

/// What Google says isn't there.
#[derive(Debug)]
struct NotThere;

impl std::fmt::Display for NotThere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Google Calendar doesn't have that event or calendar any more")
    }
}

impl std::error::Error for NotThere {}

fn times(span: TimeSpan) -> Value {
    let local = |at: DateTime<Utc>| at.format(LOCAL).to_string();
    json!({ "startTime": local(span.start()), "endTime": local(span.end()), "timeZone": ZONE })
}

/// Puts one object's fields into another.
fn with(mut one: Value, other: Value) -> Value {
    if let (Value::Object(one), Value::Object(other)) = (&mut one, other) {
        one.extend(other);
    }
    one
}

impl GooglePlan {
    pub fn new(accounts: Accounts) -> Self {
        Self {
            accounts,
            access: Mutex::default(),
        }
    }

    /// A token that lasts for a while longer.
    async fn token(&self) -> Result<String> {
        let mut held = self.access.lock().await;
        if let Some(access) = held
            .as_ref()
            .filter(|access| Utc::now() + TIME_TO_SPARE < access.expires)
        {
            return Ok(access.token.clone());
        }
        let settings = self.accounts.settings.load().await?;
        let Some(saved) = self.accounts.saved(Purpose::CopyPlan, &settings).await? else {
            bail!(
                "Friday isn't signed in to write to Google Calendar; {}",
                how_to_sign_in(Purpose::CopyPlan)
            );
        };
        let saved = SavedSignIn::parse(&saved, Purpose::CopyPlan)?;
        let access = self
            .accounts
            .access(&service_to_write(&settings.google)?, saved)
            .await?;
        Ok(held.insert(access).token.clone())
    }

    /// `tool` is always one of the names in this file, so it can go in a header as it is.
    async fn call<T: DeserializeOwned>(&self, tool: &str, arguments: Value) -> Result<T> {
        let token = self.token().await?;
        let settings = self.accounts.settings.load().await?;
        let request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": METHOD,
            "params": {
                "name": tool,
                "arguments": arguments,
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": PROTOCOL,
                    "io.modelcontextprotocol/clientInfo": { "name": "friday", "version": env!("CARGO_PKG_VERSION") },
                    // Nothing: Friday can't be asked to confirm.
                    "io.modelcontextprotocol/clientCapabilities": {},
                },
            },
        });
        // Following a redirect could send the token somewhere else.
        let post = http()
            .redirect(Policy::none())
            .build()?
            .post(Addresses::of(&settings.google)?.agents)
            .bearer_auth(token)
            .header("Accept", "application/json, text/event-stream")
            // These repeat what the body says, and MCP servers refuse a request without them.
            .header("MCP-Protocol-Version", PROTOCOL)
            .header("Mcp-Method", METHOD)
            .header("Mcp-Name", tool)
            .json(&request);
        let (status, body) = answer(post, "Google Calendar", LARGEST_ANSWER).await?;
        let message = message(&body);
        if status == StatusCode::UNAUTHORIZED {
            *self.access.lock().await = None;
        }
        let result = result(status, message)?;
        // Serde's messages can quote what it read.
        serde_json::from_value(result).map_err(|_| anyhow!("Google Calendar's answer wasn't what Friday expected"))
    }

    async fn event(&self, calendar: &str, id: &str) -> Result<Option<Event>> {
        let arguments = json!({ "calendarId": calendar, "eventId": id });
        match self.call::<Event>("get_event", arguments).await {
            Ok(event) if event.is_deleted() => Ok(None),
            Ok(event) if event.id == id => Ok(Some(event)),
            Ok(_) => bail!("Google Calendar answered about another event"),
            Err(err) if err.is::<NotThere>() => Ok(None),
            Err(err) => Err(err),
        }
    }
}

/// The JSON-RPC message in an answer, which may come as an event stream.
fn message(body: &[u8]) -> Value {
    if let Ok(message) = serde_json::from_slice(body) {
        return message;
    }
    let text = String::from_utf8_lossy(body).replace("\r\n", "\n");
    let data = |event: &str| -> String {
        let lines = event.lines().filter_map(|line| line.strip_prefix("data:"));
        lines.map(|line| line.strip_prefix(' ').unwrap_or(line)).collect()
    };
    let messages = text
        .split("\n\n")
        .filter_map(|event| serde_json::from_str::<Value>(&data(event)).ok());
    // There can be notices before the answer.
    messages
        .filter(|message| message.get("result").is_some() || message.get("error").is_some())
        .last()
        .unwrap_or_default()
}

/// What the tool returned, or what went wrong. Google's own words can have the event in them, so
/// they aren't passed on.
fn result(status: StatusCode, mut message: Value) -> Result<Value> {
    let confirm = "Google wants you to confirm this change yourself, so Friday didn't make it";
    if message["error"]["code"] == NEEDS_CONFIRMATION {
        bail!(confirm);
    }
    match status {
        StatusCode::UNAUTHORIZED => bail!(
            "Google doesn't accept Friday's sign-in for your calendar any more; {}",
            how_to_sign_in(Purpose::CopyPlan)
        ),
        StatusCode::FORBIDDEN => bail!(
            "Google doesn't let Friday write to your calendar. Check that the Google Calendar MCP API is turned on \
             in your Google Cloud project (docs/operations.md, \"The plan in Google Calendar\"), or {}",
            how_to_sign_in(Purpose::CopyPlan)
        ),
        StatusCode::TOO_MANY_REQUESTS => return Err(too_often("Google Calendar")),
        status if status.is_server_error() => {
            bail!("Google Calendar isn't working right now ({status}); Friday will try again later")
        }
        status if !status.is_success() => match message["error"]["code"].as_i64() {
            // Only the number: it says what's wrong, and can't quote an event.
            Some(code) => bail!("Google Calendar refused the request ({status}, error {code})"),
            None => bail!("Google Calendar refused the request ({status})"),
        },
        _ => {}
    }
    let mut result = message["result"].take();
    if result["resultType"] == "input_required" {
        bail!(confirm);
    }
    let text = result["content"][0]["text"].as_str().map(str::to_string);
    if result["isError"] == true {
        let says = text.unwrap_or_default().to_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| says.contains(word));
        if any(&["not found", "notfound", "404", "deleted"]) {
            return Err(anyhow!(NotThere));
        }
        if any(&["rate limit", "quota", "429"]) {
            return Err(too_often("Google Calendar"));
        }
        bail!("Google Calendar refused a change; Friday will try again later");
    }
    match result["structuredContent"].take() {
        Value::Null => text
            .and_then(|text| serde_json::from_str(&text).ok())
            .context("Google Calendar's answer made no sense"),
        structured => Ok(structured),
    }
}

#[async_trait]
impl PlanCalendar for GooglePlan {
    async fn find(&self) -> Result<String> {
        // The user may just have signed in again, with another account.
        *self.access.lock().await = None;
        let mut found = Vec::new();
        let mut next: Option<String> = None;
        for _ in 0..MOST_PAGES {
            let mut arguments = json!({ "pageSize": PER_PAGE });
            if let Some(token) = &next {
                arguments["pageToken"] = json!(token);
            }
            let page: Calendars = self.call("list_calendars", arguments).await?;
            let is_it = |calendar: &Calendar| {
                calendar.summary.trim().eq_ignore_ascii_case(NAME) && calendar.id.ends_with(MADE_BY_HAND)
            };
            found.extend(page.calendars.into_iter().filter(is_it).map(|calendar| calendar.id));
            next = page.next_page_token;
            if next.is_none() {
                break;
            }
        }
        // One that somebody shared would show them the plan.
        let mut own = Vec::new();
        for id in found {
            let arguments = json!({ "calendarId": id, "pageSize": 1 });
            let events: Events = self.call("list_events", arguments).await?;
            if events.access_role == "owner" {
                own.push(id);
            }
        }
        match own.len() {
            1 => own.pop().context("it was there"),
            0 => bail!(
                "there's no calendar called \"{NAME}\" in your Google account yet. Friday only writes to one that \
                 you make for her: in Google Calendar, next to \"Other calendars\", choose + and \"Create new \
                 calendar\", call it {NAME}, and try again"
            ),
            many => bail!(
                "you have {many} calendars called \"{NAME}\" in Google Calendar; give all but one another name, and \
                 try again"
            ),
        }
    }

    async fn look(&self, calendar: &str, watch: &Watch) -> Result<Seen> {
        let mut seen = Seen::default();
        let mut next: Option<String> = None;
        for page_number in 1.. {
            let mut arguments = with(
                json!({ "calendarId": calendar, "pageSize": PER_PAGE, "orderBy": "startTime" }),
                times(watch.span),
            );
            if let Some(token) = &next {
                arguments["pageToken"] = json!(token);
            }
            let page: Events = self.call("list_events", arguments).await?;
            let there = page.events.into_iter().filter(|event| !event.is_deleted());
            for event in there {
                seen.entries.push(event.entry()?);
            }
            next = page.next_page_token;
            if next.is_none() {
                break;
            }
            if page_number == MOST_PAGES {
                bail!("there are too many events in your \"{NAME}\" calendar for Friday to look through");
            }
        }
        for id in &watch.entries {
            if seen.entries.iter().any(|entry| entry.id == *id) {
                continue;
            }
            match self.event(calendar, id).await? {
                Some(event) => seen.entries.push(event.entry()?),
                None => seen.deleted.push(id.clone()),
            }
        }
        Ok(seen)
    }

    async fn write(&self, calendar: &str, write: &Write, title: &str) -> Result<String> {
        // Only the user has it, so there's nobody to tell.
        let place = json!({ "calendarId": calendar, "notificationLevel": "NONE" });
        let (tool, arguments) = match &write.kind {
            WriteKind::Create => {
                let new = json!({
                    "summary": title,
                    "description": copy_note(write.block.id),
                    "availability": "AVAILABILITY_BUSY",
                });
                ("create_event", with(new, times(write.block.span)))
            }
            WriteKind::Move(id) => ("update_event", with(json!({ "eventId": id }), times(write.block.span))),
            WriteKind::Retire(id) => {
                let out = json!({
                    "eventId": id,
                    "summary": retired_title(title),
                    "availability": "AVAILABILITY_FREE",
                });
                ("update_event", out)
            }
            WriteKind::Restore(id) => {
                let back = json!({ "eventId": id, "summary": title, "availability": "AVAILABILITY_BUSY" });
                ("update_event", with(back, times(write.block.span)))
            }
        };
        let event: Event = self.call(tool, with(place, arguments)).await?;
        Ok(event.id)
    }

    async fn sign_out(&self) -> Result<()> {
        *self.access.lock().await = None;
        // Google would take back every permission that this client has, and the user may read their
        // calendar with the same one. So this only forgets.
        self.accounts.forget(Purpose::CopyPlan).await
    }
}
