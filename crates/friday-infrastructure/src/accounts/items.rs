//! What an account's server and the daemon send each other, as JSON.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::TimeDelta;
use friday_application::mail::{HeldBack, Matches};
use friday_application::ports::{FoundItems, MissingEvent, Whereabouts};
use friday_application::time::parse_local_datetime;
use friday_domain::integrations::FoundCalendar;
use friday_domain::mail::{Email, MailQuery, ReceivedEmail};
use friday_domain::schedule::{Availability, EventImport, ImportedEvent, TimeSpan};
use friday_domain::work::{DueDate, ImportedTask, TaskImport};
use friday_domain::{Timestamp, Title};
use serde::{Deserialize, Serialize};

pub const LONGEST_DESCRIPTION: usize = 1000;
/// In one import, so that it fits in one answer.
pub const MOST_EVENTS: usize = 2500;

/// For titles and names, which aren't HTML: `Ana <ana@upr.edu>` has to stay whole.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Items {
    pub tasks: Vec<TaskItem>,
    /// See [`TaskImport::complete`].
    pub complete_tasks: BTreeSet<String>,
    pub events: Vec<EventItem>,
    /// See [`EventImport::complete`].
    pub events_complete: bool,
    /// See [`FoundItems::calendars`].
    pub calendars: Option<Vec<CalendarItem>>,
}

/// A [`FoundCalendar`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CalendarItem {
    pub id: String,
    pub name: String,
    pub main: bool,
    pub busy_only: Option<bool>,
}

/// A [`MissingEvent`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingItem {
    pub external_id: String,
    pub calendar: Option<String>,
}

/// A [`Whereabouts`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WhereaboutsItem {
    Gone,
    There(Box<EventItem>),
    HeldBack,
    Unknown,
}

impl From<&MissingEvent> for MissingItem {
    fn from(event: &MissingEvent) -> Self {
        Self {
            external_id: event.external_id.clone(),
            calendar: event.calendar.clone(),
        }
    }
}

impl WhereaboutsItem {
    pub fn answer(self) -> Whereabouts {
        match self {
            Self::Gone => Whereabouts::Gone,
            Self::HeldBack => Whereabouts::HeldBack,
            Self::Unknown => Whereabouts::Unknown,
            // It's there, so one that makes no sense isn't gone.
            Self::There(event) => match event.imported() {
                Ok(event) => Whereabouts::There(Box::new(event)),
                Err(_) => Whereabouts::Unknown,
            },
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EventItem {
    pub external_id: String,
    pub title: String,
    /// An instant (RFC 3339), or a date when it's all day. It begins with that day wherever the
    /// user is.
    pub start: String,
    /// The same; for an all-day event, the day after the last.
    pub end: String,
    pub all_day: bool,
    pub location: Option<String>,
    pub description: Option<String>,
    pub link: Option<String>,
    /// Marked as not taking up the user's time.
    #[serde(default)]
    pub free: bool,
    /// The id of the calendar it's in, for accounts with a choice of them.
    #[serde(default)]
    pub calendar: Option<String>,
}

/// A [`MailQuery`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MailSearch {
    pub words: Vec<String>,
    pub from: Option<String>,
    pub unread: bool,
    pub since: Option<String>,
    pub until: Option<String>,
    pub most: usize,
}

impl From<&MailQuery> for MailSearch {
    fn from(query: &MailQuery) -> Self {
        Self {
            words: query.words().to_vec(),
            from: query.from().map(str::to_string),
            unread: query.unread,
            since: query.since.map(|day| day.to_string()),
            until: query.until.map(|day| day.to_string()),
            most: query.most(),
        }
    }
}

/// An email as the service has it. The daemon hides what signs in to accounts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailItem {
    pub id: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub at: String,
    pub unread: bool,
    pub text: String,
    pub link: Option<String>,
}

/// The answer to a [`MailSearch`]: see [`Matches`](friday_application::mail::Matches).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FoundMailItem {
    pub mail: Vec<MailItem>,
    pub held_back: Option<HeldBackItem>,
    pub stopped_early: bool,
    pub just_opened: bool,
}

/// A [`HeldBack`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HeldBackItem {
    pub at_least: usize,
    pub why: Vec<String>,
}

impl FoundMailItem {
    pub fn matches(self) -> Result<Matches> {
        let mail = self.mail.into_iter().map(|email| Ok(Email::new(email.received()?)));
        Ok(Matches {
            mail: mail.collect::<Result<_>>()?,
            held_back: self
                .held_back
                .map(|HeldBackItem { at_least, why }| HeldBack { at_least, why }),
            stopped_early: self.stopped_early,
            just_opened: self.just_opened,
        })
    }
}

impl MailItem {
    pub fn received(self) -> Result<ReceivedEmail> {
        Ok(ReceivedEmail {
            id: self.id,
            from: self.from,
            to: self.to,
            subject: self.subject,
            at: Timestamp::parse(&self.at)?,
            unread: self.unread,
            text: self.text,
            link: self.link,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskItem {
    pub external_id: String,
    pub title: String,
    /// In local time, as [`DueDate`] writes it.
    pub due: Option<String>,
    pub description: Option<String>,
    pub link: Option<String>,
    pub submitted: Option<bool>,
}

impl Items {
    pub fn found(self) -> Result<FoundItems> {
        let tasks = self.tasks.into_iter().map(TaskItem::imported);
        let count = self.events.len();
        // One that makes no sense shouldn't keep the others from arriving.
        let events: Vec<_> = self
            .events
            .into_iter()
            .filter_map(|event| event.imported().ok())
            .collect();
        Ok(FoundItems {
            tasks: TaskImport {
                tasks: tasks.collect::<Result<_>>()?,
                complete: self.complete_tasks,
            },
            events: EventImport {
                complete: self.events_complete && events.len() == count,
                events,
                ..Default::default()
            },
            calendars: self.calendars.map(|all| {
                let found = all.into_iter().map(|calendar| FoundCalendar {
                    id: calendar.id,
                    name: calendar.name,
                    main: calendar.main,
                    busy_only: calendar.busy_only,
                });
                found.collect()
            }),
        })
    }
}

impl EventItem {
    fn imported(self) -> Result<ImportedEvent> {
        let start = parse_local_datetime(&self.start)?;
        // Calendars allow events without a length. They're shown for a minute.
        let end = parse_local_datetime(&self.end)?.max(start + TimeDelta::minutes(1));
        Ok(ImportedEvent {
            external_id: self.external_id,
            title: Title::new(&self.title)?,
            span: TimeSpan::new(start, end)?,
            all_day: self.all_day,
            location: self.location.filter(|text| !text.is_empty()),
            description: self.description.filter(|text| !text.is_empty()),
            link: self.link.filter(|link| link.starts_with("https://")),
            availability: if self.free {
                Availability::Free
            } else {
                Availability::Busy
            },
            calendar: self.calendar,
        })
    }
}

impl TaskItem {
    fn imported(self) -> Result<ImportedTask> {
        Ok(ImportedTask {
            external_id: self.external_id,
            title: Title::new(&self.title)?,
            due: self.due.as_deref().map(DueDate::parse).transpose()?,
            description: self.description.filter(|text| !text.is_empty()),
            // Only web links: clients open these in the browser.
            link: self.link.filter(|link| link.starts_with("https://")),
            submitted: self.submitted,
        })
    }
}
