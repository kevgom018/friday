//! The **schedule**: calendar events at fixed times, and the weekly routines the planner
//! must respect. Events are cancelled and routines deactivated, never deleted.
//!
//! A `CalendarEvent` is something in the user's day. A *domain event* ([`crate::events`]) is
//! something that happened in Friday.

use std::fmt;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveTime, Utc};

use crate::shared::{Change, Timestamp, Title, aggregate, named_enum, typed_id};
use crate::work::{Edit, Origin};

typed_id!(EventId);
typed_id!(RoutineId);

named_enum!(EventStatus {
    Confirmed = "confirmed",
    Cancelled = "cancelled",
});

named_enum!(RoutineKind {
    Sleep = "sleep",
    Class = "class",
    Work = "work",
    Exercise = "exercise",
    Meal = "meal",
    Study = "study",
    Other = "other",
});

/// A stretch of time that ends after it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSpan {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
}

impl TimeSpan {
    pub fn new(start: DateTime<Utc>, end: DateTime<Utc>) -> Result<Self> {
        if end <= start {
            bail!("the event must end after it starts");
        }
        Ok(Self { start, end })
    }

    pub fn start(self) -> DateTime<Utc> {
        self.start
    }

    pub fn end(self) -> DateTime<Utc> {
        self.end
    }

    pub fn length(self) -> Duration {
        self.end - self.start
    }
}

/// Something at a fixed time: an exam, a class session, an appointment.
#[derive(Debug, Clone, PartialEq)]
pub struct CalendarEvent {
    state: CalendarEventState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalendarEventState {
    pub id: EventId,
    pub title: Title,
    pub span: TimeSpan,
    pub all_day: bool,
    pub location: Option<String>,
    pub notes: Option<String>,
    pub status: EventStatus,
    pub origin: Origin,
}

aggregate!(CalendarEvent, CalendarEventState);

#[derive(Debug, Clone, Default)]
pub struct CalendarEventChanges {
    pub title: Option<Title>,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub all_day: Option<bool>,
    pub location: Change<String>,
    pub notes: Change<String>,
    pub status: Option<EventStatus>,
}

impl CalendarEvent {
    /// Without an end, an event lasts an hour, or a day when it's all-day.
    pub fn create(changes: CalendarEventChanges) -> Result<Self> {
        let start = changes.start.context("a new event needs a start")?;
        let title = changes.title.context("a title is required")?;
        let all_day = changes.all_day.unwrap_or(false);
        let length = if all_day { Duration::days(1) } else { Duration::hours(1) };
        let mut state = CalendarEventState {
            id: EventId::new(),
            title,
            span: TimeSpan::new(start, changes.end.unwrap_or(start + length))?,
            all_day,
            location: None,
            notes: None,
            status: changes.status.unwrap_or(EventStatus::Confirmed),
            origin: Origin::user(),
        };
        changes.location.apply(&mut state.location);
        changes.notes.apply(&mut state.notes);
        Ok(Self { state })
    }

    /// Moving the start without a new end keeps the event's length.
    pub fn edit(&mut self, changes: CalendarEventChanges) -> Result<()> {
        let state = &mut self.state;
        let start = changes.start.unwrap_or(state.span.start());
        let end = changes.end.unwrap_or(start + state.span.length());
        state.span = TimeSpan::new(start, end)?;
        if let Some(title) = changes.title {
            state.title = title;
        }
        state.all_day = changes.all_day.unwrap_or(state.all_day);
        changes.location.apply(&mut state.location);
        changes.notes.apply(&mut state.notes);
        state.status = changes.status.unwrap_or(state.status);
        Ok(())
    }
}

/// A local time of day, `HH:MM`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClockTime(NaiveTime);

impl ClockTime {
    pub fn parse(text: &str) -> Result<Self> {
        match NaiveTime::parse_from_str(text.trim(), "%H:%M") {
            Ok(time) => Ok(Self(time)),
            Err(_) => bail!("`{text}` is not a time; use HH:MM (24-hour)"),
        }
    }
}

impl fmt::Display for ClockTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%H:%M"))
    }
}

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// At least one day of the week, in order, without repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weekdays(Vec<&'static str>);

impl Weekdays {
    /// Accepts `mon`, `Monday`, `MON`...
    pub fn new(days: impl IntoIterator<Item = impl AsRef<str>>) -> Result<Self> {
        let mut chosen = [false; 7];
        for day in days {
            let day = day.as_ref().trim().to_lowercase();
            let short: String = day.chars().take(3).collect();
            match WEEKDAYS.iter().position(|known| *known == short) {
                Some(index) => chosen[index] = true,
                None => bail!("`{day}` is not a weekday; use mon, tue, wed, thu, fri, sat or sun"),
            }
        }
        let days: Vec<_> = WEEKDAYS
            .into_iter()
            .zip(chosen)
            .filter_map(|(day, chosen)| chosen.then_some(day))
            .collect();
        if days.is_empty() {
            bail!("a routine needs at least one day");
        }
        Ok(Self(days))
    }

    pub fn as_slice(&self) -> &[&'static str] {
        &self.0
    }
}

/// A weekly commitment: sleep, classes, the gym.
#[derive(Debug, Clone, PartialEq)]
pub struct Routine {
    state: RoutineState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RoutineState {
    pub id: RoutineId,
    pub title: Title,
    pub kind: RoutineKind,
    pub days: Weekdays,
    pub start: ClockTime,
    /// Earlier than `start` means it ends the next day.
    pub end: ClockTime,
    pub active: bool,
    pub notes: Option<String>,
}

aggregate!(Routine, RoutineState);

#[derive(Debug, Clone, Default)]
pub struct RoutineChanges {
    pub title: Option<Title>,
    pub kind: Option<RoutineKind>,
    pub days: Option<Weekdays>,
    pub start: Option<ClockTime>,
    pub end: Option<ClockTime>,
    pub active: Option<bool>,
    pub notes: Change<String>,
}

impl Routine {
    pub fn create(changes: RoutineChanges) -> Result<Self> {
        let title = changes.title.context("a title is required")?;
        let (Some(days), Some(start), Some(end)) = (changes.days, changes.start, changes.end) else {
            bail!("a new routine needs days, start_time and end_time");
        };
        let mut state = RoutineState {
            id: RoutineId::new(),
            title,
            kind: changes.kind.unwrap_or(RoutineKind::Other),
            days,
            start,
            end,
            active: changes.active.unwrap_or(true),
            notes: None,
        };
        changes.notes.apply(&mut state.notes);
        Ok(Self { state })
    }

    pub fn edit(&mut self, changes: RoutineChanges) {
        let state = &mut self.state;
        if let Some(title) = changes.title {
            state.title = title;
        }
        if let Some(days) = changes.days {
            state.days = days;
        }
        state.kind = changes.kind.unwrap_or(state.kind);
        state.start = changes.start.unwrap_or(state.start);
        state.end = changes.end.unwrap_or(state.end);
        state.active = changes.active.unwrap_or(state.active);
        changes.notes.apply(&mut state.notes);
    }
}

/// Where calendar events are kept. Implemented by `friday-infrastructure`. `now` stamps the
/// row; it isn't part of the model.
#[async_trait]
pub trait EventRepository: Send + Sync {
    async fn add(&self, event: &CalendarEvent, now: Timestamp) -> Result<()>;
    async fn find(&self, id: EventId) -> Result<Option<CalendarEvent>>;
    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<EventId>>;
    /// Events overlapping `window`, earliest first. Cancelled ones only if asked for.
    async fn list(&self, window: TimeSpan, include_cancelled: bool) -> Result<Vec<CalendarEvent>>;
    async fn update(&self, id: EventId, now: Timestamp, edit: Edit<'_, CalendarEvent>)
    -> Result<Option<CalendarEvent>>;
}

/// Where routines are kept.
#[async_trait]
pub trait RoutineRepository: Send + Sync {
    async fn add(&self, routine: &Routine, now: Timestamp) -> Result<()>;
    async fn find(&self, id: RoutineId) -> Result<Option<Routine>>;
    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<RoutineId>>;
    /// By start time. Inactive routines only if asked for.
    async fn list(&self, include_inactive: bool) -> Result<Vec<Routine>>;
    async fn update(&self, id: RoutineId, now: Timestamp, edit: Edit<'_, Routine>) -> Result<Option<Routine>>;
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn hour(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 1, 15, hour, 0, 0).unwrap()
    }

    fn exam() -> CalendarEventChanges {
        CalendarEventChanges {
            title: Some(Title::new("Exam").unwrap()),
            start: Some(hour(9)),
            ..Default::default()
        }
    }

    #[test]
    fn events_have_default_lengths_and_keep_them_when_moved() {
        let mut event = CalendarEvent::create(exam()).unwrap();
        assert_eq!(event.span.end(), hour(10));
        event
            .edit(CalendarEventChanges {
                end: Some(hour(12)),
                ..Default::default()
            })
            .unwrap();
        event
            .edit(CalendarEventChanges {
                start: Some(hour(13)),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(event.span.end(), hour(16));
        let all_day = CalendarEvent::create(CalendarEventChanges {
            all_day: Some(true),
            ..exam()
        })
        .unwrap();
        assert_eq!(all_day.span.length(), Duration::days(1));
    }

    #[test]
    fn a_rejected_edit_changes_nothing() {
        let mut event = CalendarEvent::create(exam()).unwrap();
        let before = event.clone();
        let backwards = CalendarEventChanges {
            title: Some(Title::new("Other").unwrap()),
            end: Some(hour(8)),
            ..Default::default()
        };
        assert!(event.edit(backwards).is_err());
        assert_eq!(event, before);
    }

    #[test]
    fn weekdays_are_normalized() {
        assert_eq!(
            Weekdays::new(["Sunday", "mon", "MON"]).unwrap().as_slice(),
            ["mon", "sun"]
        );
        assert!(Weekdays::new(["funday"]).is_err());
        assert!(Weekdays::new(Vec::<String>::new()).is_err());
        assert_eq!(ClockTime::parse("7:05").unwrap().to_string(), "07:05");
        assert!(ClockTime::parse("25:00").is_err());
    }
}
