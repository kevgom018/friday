//! Writing the plan to the user's own "Friday" calendar, through Google's server for AI agents
//! (docs/decisions/0033-the-plan-in-google-calendar.md).
//!
//! Google may want a person to confirm something. Friday never answers that for the user. For
//! everything but deleting, she uses the address for programs that can't be asked, and what Google
//! still wants confirmed isn't done. Deleting needs the other one, whose questions she passes on
//! (docs/decisions/0038-friday-deletes-her-own-events.md).

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use friday_application::ports::{Deletion, PlanCalendar, Reply};
use friday_domain::planning::{
    Entry, Leftover, Seen, Watch, Write, WriteKind, copied_block, copy_note, is_retired_title, retired_title,
};
use friday_domain::schedule::TimeSpan;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::tools::{Outcome, Refusal, Server, refusal};
use super::{Addresses, service_to_write};
use crate::accounts::oauth::{Access, SavedSignIn};
use crate::accounts::{Accounts, Purpose, how_to_sign_in};

/// The calendar that the user makes for this.
const NAME: &str = "Friday";
/// Calendars that people make have ids that end like this. The one that an account comes with
/// doesn't.
const MADE_BY_HAND: &str = "@group.calendar.google.com";
const PER_PAGE: u32 = 250;
const MOST_PAGES: usize = 20;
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
    #[serde(default)]
    attendees: Vec<Value>,
    #[serde(default)]
    recurrence: Vec<String>,
    created: Option<String>,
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

    /// As Friday left it when its block went out of the plan. If the user gave it another title, made
    /// it repeat or invited somebody, it's theirs now.
    fn is_leftover(&self, leftover: &Leftover) -> bool {
        self.id == leftover.entry
            && copied_block(&self.description) == Some(leftover.block.id)
            && is_retired_title(&self.summary)
            && self.attendees.is_empty()
            && self.recurrence.is_empty()
    }

    fn entry(self) -> Result<Entry> {
        let instant = |when: &Option<When>| when.as_ref().map_or(Ok(None), When::instant);
        let span = instant(&self.start)?.zip(instant(&self.end)?);
        Ok(Entry {
            block: copied_block(&self.description),
            retired: is_retired_title(&self.summary),
            created: self
                .created
                .and_then(|at| DateTime::parse_from_rfc3339(&at).ok())
                .map(|at| at.to_utc()),
            span: span.and_then(|(start, end)| TimeSpan::new(start, end).ok()),
            id: self.id,
        })
    }
}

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

    /// The one without questions, or the one with them.
    async fn server(&self, can_ask: bool) -> Result<Server> {
        let token = self.token().await?;
        let settings = self.accounts.settings.load().await?;
        let addresses = Addresses::of(&settings.google)?;
        Ok(Server {
            address: if can_ask {
                addresses.calendar_with_questions
            } else {
                addresses.calendar_tools
            },
            token,
            product: "Google Calendar",
            purpose: Purpose::CopyPlan,
        })
    }

    async fn call<T: DeserializeOwned>(&self, tool: &str, arguments: Value) -> Result<T> {
        let result = self.server(false).await?.call(tool, arguments).await;
        self.keep_token_if_good(&result).await;
        result
    }

    async fn keep_token_if_good<T>(&self, result: &Result<T>) {
        let refusal = result.as_ref().err().and_then(refusal);
        if matches!(refusal, Some(Refusal::SignedOut(_))) {
            *self.access.lock().await = None;
        }
    }

    async fn event(&self, calendar: &str, id: &str) -> Result<Option<Event>> {
        let arguments = json!({ "calendarId": calendar, "eventId": id });
        match self.call::<Event>("get_event", arguments).await {
            Ok(event) if event.is_deleted() => Ok(None),
            Ok(event) if event.id == id => Ok(Some(event)),
            Ok(_) => bail!("Google Calendar answered about another event"),
            Err(err) if refusal(&err) == Some(Refusal::NotThere) => Ok(None),
            Err(err) => Err(err),
        }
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

    async fn delete(&self, calendar: &str, leftover: &Leftover, reply: Option<&Reply>) -> Result<Deletion> {
        // Also before the user's answer is passed on: they may have changed it in the meantime.
        match self.event(calendar, &leftover.entry).await? {
            None => return Ok(Deletion::Gone),
            Some(event) if !event.is_leftover(leftover) => return Ok(Deletion::Changed),
            Some(_) => {}
        }
        // Google binds the user's answer to exactly these.
        let arguments = json!({
            "calendarId": calendar,
            "eventId": leftover.entry,
            "notificationLevel": "NONE",
        });
        let result = self.server(true).await?.ask("delete_event", arguments, reply).await;
        self.keep_token_if_good(&result).await;
        match result {
            Ok(Outcome::Done) => Ok(Deletion::Deleted),
            Ok(Outcome::Asks(question)) => Ok(Deletion::Asks(question)),
            Err(err) => match refusal(&err) {
                Some(Refusal::NotThere) => Ok(Deletion::Gone),
                Some(Refusal::Declined) => Ok(Deletion::Declined),
                Some(Refusal::Blocked) => Ok(Deletion::Refused),
                _ => Err(err),
            },
        }
    }

    async fn sign_out(&self) -> Result<()> {
        *self.access.lock().await = None;
        // Google would take back every permission that this client has, and the user may read their
        // calendar with the same one. So this only forgets.
        self.accounts.forget(Purpose::CopyPlan).await
    }
}
