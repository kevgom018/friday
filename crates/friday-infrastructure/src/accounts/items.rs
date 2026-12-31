//! What an account's server and the daemon send each other, as JSON.

use std::collections::BTreeSet;

use anyhow::Result;
use chrono::TimeDelta;
use friday_application::ports::FoundItems;
use friday_application::time::parse_local_datetime;
use friday_domain::mail::{MailQuery, ReceivedEmail};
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
            },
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
