//! Reading the user's calendars through Google's server for AI agents
//! (docs/decisions/0039-reading-google-calendar-over-mcp.md).
//!
//! It never says which calendars the user keeps visible, so they choose in Friday. And in accounts of
//! a school or a company it can leave out events that somebody outside wrote, without a word. So an
//! event that's suddenly missing is asked for by its id before it counts as gone.

use std::sync::Arc;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use friday_application::imports;
use friday_domain::work::ImportWindow;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use super::tools::{Refusal, Server, refusal};
use crate::accounts::items::{
    CalendarItem, EventItem, Items, LONGEST_DESCRIPTION, MOST_EVENTS, MissingItem, WhereaboutsItem, one_line,
};
use crate::web::text::plain;

/// The most that Google gives.
const PER_PAGE: u32 = 250;
const MOST_PAGES: usize = 20;
/// Of missing events, in one go. The rest can wait for the next time: the user's whole day has 5,000
/// requests.
const MOST_QUESTIONS: usize = 40;
const AT_ONCE: usize = 5;
/// Without these it leaves out birthdays. Where the user works from isn't something in their day.
const KINDS: &[&str] = &["DEFAULT", "OUT_OF_OFFICE", "FOCUS_TIME", "FROM_GMAIL", "BIRTHDAY"];
/// The ids of calendars that somebody made or subscribed to end like this. The one that an
/// account comes with has an email address.
const NOT_THE_MAIN_ONE: &str = "calendar.google.com";
/// Google wants times without an offset, and their zone apart.
const LOCAL: &str = "%Y-%m-%dT%H:%M:%S";
const ZONE: &str = "UTC";

#[derive(Clone)]
pub struct Calendars(Arc<Server>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CalendarPage {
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
struct EventPage {
    #[serde(default)]
    events: Vec<Event>,
    /// What the user can do with the calendar.
    #[serde(default)]
    access_role: String,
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
    #[serde(default)]
    availability: String,
    #[serde(default)]
    attendees: Vec<Attendee>,
    #[serde(default)]
    recurrence: Vec<String>,
    recurring_event_id: Option<String>,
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

/// What one calendar has in the window.
#[derive(Default)]
struct Found {
    events: Vec<EventItem>,
    is_owner: bool,
    busy_only: bool,
    /// Whether that's all of it.
    complete: bool,
}

/// One question about missing events. Those of one series share it: what Google holds back is held
/// back whole.
#[derive(PartialEq, Eq)]
struct Asked {
    calendar: Option<String>,
    id: String,
    is_series: bool,
}

impl Calendars {
    pub fn new(server: Server) -> Self {
        Self(Arc::new(server))
    }

    /// Everything in the window, from the calendars with these ids or from all of them. Each
    /// occurrence of a repeating event comes with its own changes.
    pub async fn import(&self, window: ImportWindow, chosen: Option<Vec<String>>) -> Result<Items> {
        let mut listed = Vec::new();
        let mut complete = true;
        let mut read = Vec::new();
        for calendar in self.list().await? {
            let mut item = CalendarItem {
                name: match one_line(&calendar.summary) {
                    name if name.is_empty() => "(no name)".into(),
                    name => name,
                },
                id: calendar.id,
                ..Default::default()
            };
            if chosen.as_ref().is_none_or(|chosen| chosen.contains(&item.id)) {
                let found = self.events(&item.id, window).await?;
                item.main = found.is_owner && is_own_address(&item.id);
                item.busy_only = Some(found.busy_only);
                complete &= found.complete;
                read.push((item.main, found.events));
            }
            listed.push(item);
        }
        // An event that's in two of them counts in the user's own.
        read.sort_by_key(|(is_main, _)| !is_main);
        let mut events: Vec<_> = read.into_iter().flat_map(|(_, events)| events).collect();
        if events.len() > MOST_EVENTS {
            events.truncate(MOST_EVENTS);
            complete = false;
        }
        Ok(Items {
            events,
            events_complete: complete,
            calendars: Some(listed),
            ..Items::default()
        })
    }

    /// The calendars in the user's list, those of people before those that somebody made.
    async fn list(&self) -> Result<Vec<Calendar>> {
        let mut all = Vec::new();
        let mut arguments = json!({ "pageSize": PER_PAGE });
        for _ in 0..MOST_PAGES {
            let page: CalendarPage = self.0.call("list_calendars", arguments.clone()).await?;
            all.extend(page.calendars);
            match page.next_page_token.filter(|token| !token.is_empty()) {
                Some(token) => arguments["pageToken"] = json!(token),
                None => break,
            }
        }
        if all.is_empty() {
            // Everybody has one. Believing it would forget what the user chose.
            bail!("Google Calendar didn't list any calendars; Friday will try again later");
        }
        all.sort_by_key(|calendar| !is_own_address(&calendar.id));
        Ok(all)
    }

    async fn events(&self, calendar: &str, window: ImportWindow) -> Result<Found> {
        let days = imports::days(window)?;
        let local = |at: DateTime<Utc>| at.format(LOCAL).to_string();
        let mut arguments = json!({
            "calendarId": calendar,
            "startTime": local(days.start()),
            "endTime": local(days.end()),
            "timeZone": ZONE,
            "eventType": KINDS,
            // An order that only separate occurrences can be put in.
            "orderBy": "startTime",
            "pageSize": PER_PAGE,
        });
        let mut found = Found::default();
        for _ in 0..MOST_PAGES {
            let page: EventPage = match self.0.call("list_events", arguments.clone()).await {
                Ok(page) => page,
                // One that was shared and no longer is shouldn't keep the others from arriving.
                Err(err) if matches!(refusal(&err), Some(Refusal::NotThere | Refusal::NeedsYou(_))) => {
                    return Ok(Found::default());
                }
                Err(err) => return Err(err),
            };
            found.is_owner = page.access_role == "owner";
            found.busy_only = page.access_role == "freeBusyReader";
            if found.busy_only {
                found.complete = true;
                return Ok(found);
            }
            if page.events.iter().any(Event::is_whole_series) {
                // Friday has the occurrences, so all of them would look gone.
                bail!("Google Calendar sent a repeating event without its dates, which Friday can't read");
            }
            found
                .events
                .extend(page.events.into_iter().filter_map(|event| event.item(calendar)));
            match page.next_page_token.filter(|token| !token.is_empty()) {
                Some(token) => arguments["pageToken"] = json!(token),
                None => {
                    found.complete = true;
                    break;
                }
            }
        }
        Ok(found)
    }

    /// What became of events that an import should have had. One answer for each.
    pub async fn look_for(&self, missing: &[MissingItem], calendars: &[String]) -> Result<Vec<WhereaboutsItem>> {
        let mut questions: Vec<Asked> = Vec::new();
        let mut about = Vec::new();
        for event in missing {
            let id = event.external_id.strip_prefix("event:").unwrap_or(&event.external_id);
            let series = series_of(id);
            let asked = Asked {
                calendar: event.calendar.clone(),
                id: series.unwrap_or(id).to_string(),
                is_series: series.is_some(),
            };
            let place = questions.iter().position(|known| *known == asked);
            about.push(place.unwrap_or(questions.len()));
            if place.is_none() {
                questions.push(asked);
            }
        }
        let mut answers = vec![WhereaboutsItem::Unknown; questions.len()];
        let mut waiting = questions.into_iter().take(MOST_QUESTIONS).enumerate();
        let mut asking = JoinSet::new();
        loop {
            while asking.len() < AT_ONCE
                && let Some((place, asked)) = waiting.next()
            {
                let (reader, calendars) = (self.clone(), calendars.to_vec());
                asking.spawn(async move { (place, reader.ask(asked, &calendars).await) });
            }
            match asking.join_next().await {
                Some(answered) => {
                    let (place, answer) = answered?;
                    answers[place] = answer;
                }
                None => break,
            }
        }
        Ok(about.into_iter().map(|place| answers[place].clone()).collect())
    }

    async fn ask(&self, asked: Asked, calendars: &[String]) -> WhereaboutsItem {
        // From before Friday kept in which one it is.
        let calendars = asked.calendar.as_ref().map_or(calendars, std::slice::from_ref);
        for calendar in calendars {
            let arguments = json!({ "calendarId": calendar, "eventId": asked.id });
            match self.0.call::<Event>("get_event", arguments).await {
                // Google doesn't hold the series back, so an occurrence that's missing was deleted.
                Ok(_) if asked.is_series => return WhereaboutsItem::Gone,
                Ok(event) => {
                    let there = event.item(calendar);
                    return there.map_or(WhereaboutsItem::Gone, |event| WhereaboutsItem::There(Box::new(event)));
                }
                Err(err) => match refusal(&err) {
                    Some(Refusal::NotThere) => {}
                    Some(Refusal::NeedsYou(_) | Refusal::Blocked | Refusal::Declined) => {
                        return WhereaboutsItem::HeldBack;
                    }
                    Some(Refusal::SignedOut(_)) | None => return WhereaboutsItem::Unknown,
                },
            }
        }
        WhereaboutsItem::Gone
    }
}

fn is_own_address(calendar: &str) -> bool {
    calendar.contains('@') && !calendar.ends_with(NOT_THE_MAIN_ONE)
}

/// The id of the series, for one of its occurrences: those end with the time that they were planned
/// for, as in `abc_20270115T130000Z`, or its day.
fn series_of(id: &str) -> Option<&str> {
    let (series, planned) = id.rsplit_once('_')?;
    let are_digits = |text: &str| text.chars().all(|c| c.is_ascii_digit());
    let is_day = |text: &str| text.len() == 8 && are_digits(text);
    let is_planned = match planned.split_once('T') {
        Some((day, time)) => {
            let time = time.strip_suffix('Z')?;
            is_day(day) && time.len() == 6 && are_digits(time)
        }
        None => is_day(planned),
    };
    (is_planned && !series.is_empty()).then_some(series)
}

impl Event {
    fn is_whole_series(&self) -> bool {
        !self.recurrence.is_empty() && self.recurring_event_id.is_none()
    }

    /// `None` for what isn't in the user's day: cancelled, declined, or only saying where they work.
    fn item(self, calendar: &str) -> Option<EventItem> {
        let declined = |attendee: &Attendee| attendee.is_user && attendee.response_status == "declined";
        if self.status == "cancelled" || self.event_type == "WORKING_LOCATION" || self.attendees.iter().any(declined) {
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
            free: self.availability == "AVAILABILITY_FREE" || self.event_type == "BIRTHDAY",
            calendar: Some(calendar.to_string()),
        })
    }
}

/// The calendars that an import is asked for.
pub fn chosen(input: &Value) -> Result<Option<Vec<String>>> {
    Ok(serde_json::from_value(input["calendars"].clone())?)
}

#[cfg(test)]
mod tests {
    use super::series_of;

    #[test]
    fn an_occurrence_has_the_id_of_its_series_in_its_own() {
        assert_eq!(series_of("abc_20270115T130000Z"), Some("abc"));
        assert_eq!(series_of("abc_R20270101T130000_20270115"), Some("abc_R20270101T130000"));
        for single in [
            "abc",
            "_60q30c1g60o30e1i60o4ac",
            "abc_2027",
            "_20270115",
            "abc_20270115T1300",
        ] {
            assert_eq!(series_of(single), None, "{single}");
        }
    }
}
