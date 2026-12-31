//! The **schedule**: calendar events at fixed times, and the weekly routines the planner
//! must respect. Events are cancelled and routines deactivated, never deleted.
//!
//! A `CalendarEvent` is something in the user's day. A *domain event* ([`crate::events`]) is
//! something that happened in Friday.

use std::collections::{HashMap, HashSet};
use std::fmt;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Duration, NaiveTime, Utc, Weekday};

use crate::conversations::PrivateSources;
use crate::shared::{Change, Timestamp, Title, aggregate, named_enum, typed_id};
use crate::work::{Edit, Origin, Reconcile};

typed_id!(EventId);
typed_id!(RoutineId);

named_enum!(EventStatus {
    Confirmed = "confirmed",
    Cancelled = "cancelled",
});

named_enum!(
    /// Whether something takes up the user's time, or can happen beside other things.
    Availability {
        Busy = "busy",
        Free = "free",
    }
);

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

    pub fn overlaps(self, other: Self) -> bool {
        self.start < other.end && self.end > other.start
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
    /// The user's own decision: an imported event they cancel here stays in its calendar.
    pub status: EventStatus,
    /// The user's own answer to whether it takes up their time. `None` leaves it to
    /// [`CalendarEvent::availability`].
    pub availability: Option<Availability>,
    pub origin: Origin,
    pub details: EventDetails,
    /// Whose private content it may hold: what a private conversation or a private item left in it.
    pub private: PrivateSources,
}

/// What the calendar an event was imported from says about it, besides its title, time and place.
/// All of those belong to that calendar (docs/decisions/0024-who-owns-imported-items.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventDetails {
    pub description: Option<String>,
    pub link: Option<String>,
    /// How it's marked there. Calendars call it "show as".
    pub availability: Availability,
    /// Cancelled, removed or declined there.
    pub gone: bool,
    /// The id of the one of the account's calendars that it's in, if the account says.
    pub calendar: Option<String>,
}

impl Default for EventDetails {
    fn default() -> Self {
        Self {
            description: None,
            link: None,
            availability: Availability::Busy,
            gone: false,
            calendar: None,
        }
    }
}

aggregate!(CalendarEvent, CalendarEventState);

/// An event as the calendar it comes from has it now. Each occurrence of a repeating one is an
/// event of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedEvent {
    pub external_id: String,
    pub title: Title,
    pub span: TimeSpan,
    pub all_day: bool,
    pub location: Option<String>,
    pub description: Option<String>,
    pub link: Option<String>,
    pub availability: Availability,
    /// See [`EventDetails::calendar`].
    pub calendar: Option<String>,
}

impl ImportedEvent {
    /// Its id in the calendar it comes from. `external_id` starts with what kind of thing it is, as in
    /// `event:abc`, because accounts have others too.
    pub fn id_there(&self) -> &str {
        self.external_id.strip_prefix("event:").unwrap_or(&self.external_id)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventImport {
    pub events: Vec<ImportedEvent>,
    /// Whether that's every event in the window. Only then does a missing one mean that it's gone.
    pub complete: bool,
    /// The calendars that they come from, if the account says. The user doesn't want what's in the
    /// others.
    pub calendars: Option<HashSet<String>>,
    /// The `external_id`s of events that are missing here and still in their calendar: the account
    /// doesn't let Friday read them any more, or couldn't say.
    pub kept: HashSet<String>,
}

impl EventImport {
    /// Whether it's in a calendar that the user doesn't want read.
    fn is_unwanted(&self, event: &CalendarEvent) -> bool {
        let calendars = self.calendars.as_ref().zip(event.details.calendar.as_ref());
        calendars.is_some_and(|(wanted, calendar)| !wanted.contains(calendar))
    }

    /// The events here that a complete import should have had and didn't. An account that leaves
    /// things out can be asked about them before they count as gone.
    pub fn missing<'a>(&self, here: &'a [CalendarEvent], window: TimeSpan) -> Vec<&'a CalendarEvent> {
        if !self.complete {
            return Vec::new();
        }
        let found: HashSet<_> = self.events.iter().map(|event| event.external_id.as_str()).collect();
        let is_missing = |event: &&CalendarEvent| {
            let id = event.origin.external_id.as_deref();
            id.is_some_and(|id| !found.contains(id))
                && !event.details.gone
                && event.span.overlaps(window)
                && !self.is_unwanted(event)
        };
        here.iter().filter(is_missing).collect()
    }

    /// The calendars that the events already here come from.
    pub fn calendars_in_use(&self, here: &[CalendarEvent]) -> HashSet<String> {
        let known = here.iter().filter(|event| !event.details.gone);
        let known: HashSet<_> = known.filter_map(|event| event.origin.external_id.as_deref()).collect();
        // One event can be in two calendars. As everywhere, the first one counts.
        let mut seen = HashSet::new();
        let first = self.events.iter().filter(|event| seen.insert(&event.external_id));
        first
            .filter(|event| known.contains(event.external_id.as_str()))
            .filter_map(|event| event.calendar.clone())
            .collect()
    }
}

/// Compares what's here from `source` with what it has now in `window`, and returns the events to
/// save: new ones, and those that changed. The same rules as for tasks
/// ([`reconcile_tasks`](crate::work::reconcile_tasks)). Events outside the window weren't asked
/// about, so they stay as they are.
pub fn reconcile_events(
    source: &str,
    here: Vec<CalendarEvent>,
    import: &EventImport,
    window: TimeSpan,
) -> Vec<CalendarEvent> {
    let mut here: HashMap<String, CalendarEvent> = here
        .into_iter()
        .filter_map(|event| Some((event.origin.external_id.clone()?, event)))
        .collect();
    let mut changed = Vec::new();
    let mut seen = HashSet::new();
    for item in &import.events {
        if !seen.insert(&item.external_id) {
            continue;
        }
        match here.remove(&item.external_id) {
            Some(mut event) => {
                if event.follow(item) {
                    changed.push(event);
                }
            }
            None if item.span.overlaps(window) => changed.push(CalendarEvent::import(source, item)),
            None => {}
        }
    }
    let is_lost = |(id, event): &(String, CalendarEvent)| {
        let is_gone = import.complete && event.span.overlaps(window) && !import.kept.contains(id);
        is_gone || import.is_unwanted(event)
    };
    let lost = here.into_iter().filter(is_lost);
    changed.extend(lost.filter_map(|(_, event)| event.lose()));
    changed
}

#[derive(Debug, Clone, Default)]
pub struct CalendarEventChanges {
    pub title: Option<Title>,
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub all_day: Option<bool>,
    pub location: Change<String>,
    pub notes: Change<String>,
    pub status: Option<EventStatus>,
    /// `Clear` goes back to deciding by itself.
    pub availability: Change<Availability>,
    /// Added to what it has.
    pub private: PrivateSources,
}

impl CalendarEvent {
    /// Whose private content is in it.
    pub fn private(&self) -> PrivateSources {
        let mut private = self.origin.private();
        private.add(&self.state.private);
        private
    }

    /// Whether the planner has to keep this time free. Unless the user said, a timed event does,
    /// except when its calendar marks it as free. An all-day event doesn't: most are birthdays,
    /// holidays and deadlines.
    pub fn availability(&self) -> Availability {
        let state = &self.state;
        if state.status == EventStatus::Cancelled || state.details.gone {
            return Availability::Free;
        }
        state.availability.unwrap_or(match state.all_day {
            true => Availability::Free,
            false => state.details.availability,
        })
    }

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
            availability: None,
            origin: Origin::user(),
            details: EventDetails::default(),
            private: changes.private,
        };
        changes.location.apply(&mut state.location);
        changes.notes.apply(&mut state.notes);
        changes.availability.apply(&mut state.availability);
        Ok(Self { state })
    }

    fn import(source: &str, item: &ImportedEvent) -> Self {
        let mut event = Self {
            state: CalendarEventState {
                id: EventId::new(),
                title: item.title.clone(),
                span: item.span,
                all_day: item.all_day,
                location: None,
                notes: None,
                status: EventStatus::Confirmed,
                availability: None,
                origin: Origin {
                    source: source.to_string(),
                    external_id: Some(item.external_id.clone()),
                },
                details: EventDetails::default(),
                private: PrivateSources::default(),
            },
        };
        event.follow(item);
        event
    }

    /// Takes over what its calendar says now. Returns whether anything changed.
    fn follow(&mut self, item: &ImportedEvent) -> bool {
        let before = self.state.clone();
        let state = &mut self.state;
        state.title = item.title.clone();
        state.span = item.span;
        state.all_day = item.all_day;
        state.location = item.location.clone();
        state.details = EventDetails {
            description: item.description.clone(),
            link: item.link.clone(),
            availability: item.availability,
            gone: false,
            calendar: item.calendar.clone(),
        };
        self.state != before
    }

    /// Its calendar doesn't have it any more. `None` if that was known.
    fn lose(mut self) -> Option<Self> {
        let was_here = !std::mem::replace(&mut self.state.details.gone, true);
        was_here.then_some(self)
    }

    /// Moving the start without a new end keeps the event's length. An imported event's title, time
    /// and place belong to its calendar: the next import would undo a change made here.
    pub fn edit(&mut self, changes: CalendarEventChanges) -> Result<()> {
        let mut state = self.state.clone();
        let start = changes.start.unwrap_or(state.span.start());
        let end = changes.end.unwrap_or(start + state.span.length());
        state.span = TimeSpan::new(start, end)?;
        if let Some(title) = changes.title {
            state.title = title;
        }
        state.all_day = changes.all_day.unwrap_or(state.all_day);
        changes.location.apply(&mut state.location);
        let same = state == self.state;
        if self.state.origin.is_imported() && !same {
            bail!(
                "this event comes from {}, so its title, time and place can only be changed there; its notes, whether \
                 it takes up your time and whether it's cancelled for you can be changed here",
                state.origin.source
            );
        }
        changes.notes.apply(&mut state.notes);
        state.status = changes.status.unwrap_or(state.status);
        changes.availability.apply(&mut state.availability);
        state.private.add(&changes.private);
        self.state = state;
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

    pub fn time(self) -> NaiveTime {
        self.0
    }
}

impl fmt::Display for ClockTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.format("%H:%M"))
    }
}

const WEEKDAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// `mon`, `tue`...
pub fn short_name(day: Weekday) -> &'static str {
    WEEKDAYS[day.num_days_from_monday() as usize]
}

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

    pub fn includes(&self, day: Weekday) -> bool {
        self.0.contains(&short_name(day))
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
    /// Whose private content it may hold: what a private conversation or a private item left in it.
    pub private: PrivateSources,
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
    /// Added to what it has.
    pub private: PrivateSources,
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
            private: changes.private,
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
        state.private.add(&changes.private);
    }
}

/// Where calendar events are kept. Implemented by `friday-infrastructure`. `now` stamps the
/// row; it isn't part of the model.
#[async_trait]
pub trait EventRepository: Send + Sync {
    async fn add(&self, event: &CalendarEvent, now: Timestamp) -> Result<()>;
    async fn find(&self, id: EventId) -> Result<Option<CalendarEvent>>;
    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<EventId>>;
    /// Events overlapping `window`, earliest first. Cancelled ones, here or in the calendar they
    /// come from, only if asked for.
    async fn list(&self, window: TimeSpan, include_cancelled: bool) -> Result<Vec<CalendarEvent>>;
    async fn update(&self, id: EventId, now: Timestamp, edit: Edit<'_, CalendarEvent>)
    -> Result<Option<CalendarEvent>>;
    /// Hands `reconcile` every event from `source` and saves the ones it returns, all or none.
    /// Returns how many.
    async fn import(&self, source: &str, now: Timestamp, reconcile: Reconcile<'_, CalendarEvent>) -> Result<usize>;
    /// Every event from `source`, also those that are gone there.
    async fn imported(&self, source: &str) -> Result<Vec<CalendarEvent>>;
    /// Deletes every event from `source`, with the user's notes on them. Returns how many.
    async fn forget(&self, source: &str) -> Result<usize>;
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

    fn meeting(from: u32) -> ImportedEvent {
        ImportedEvent {
            external_id: "event:1".into(),
            title: Title::new("Meeting").unwrap(),
            span: TimeSpan::new(hour(from), hour(from + 1)).unwrap(),
            all_day: false,
            location: Some("Room 2".into()),
            description: None,
            link: None,
            availability: Availability::Busy,
            calendar: None,
        }
    }

    fn all(events: &[ImportedEvent]) -> EventImport {
        EventImport {
            events: events.to_vec(),
            complete: true,
            ..Default::default()
        }
    }

    #[test]
    fn imported_events_follow_their_calendar_and_keep_what_is_the_users() {
        let day = TimeSpan::new(hour(0), hour(23)).unwrap();
        let import = |here, found: &EventImport| reconcile_events("google", here, found, day);
        let mut event = import(vec![], &all(&[meeting(9), meeting(9)])).remove(0);
        assert_eq!(import(vec![event.clone()], &all(&[meeting(9)])), []);
        let mine = CalendarEventChanges {
            notes: Change::Set("bring the form".into()),
            status: Some(EventStatus::Cancelled),
            ..Default::default()
        };
        event.edit(mine).unwrap();

        let moved = import(vec![event], &all(&[meeting(14)])).remove(0);
        assert_eq!(moved.span.start(), hour(14));
        assert_eq!(moved.status, EventStatus::Cancelled);
        assert_eq!(moved.notes.as_deref(), Some("bring the form"));

        // Missing from half an answer means nothing; from a whole one, that it's gone.
        assert_eq!(import(vec![moved.clone()], &EventImport::default()), []);
        let lost = import(vec![moved], &all(&[])).remove(0);
        assert!(lost.details.gone);
        assert_eq!(import(vec![lost.clone()], &all(&[])), []);
        assert!(!import(vec![lost], &all(&[meeting(14)]))[0].details.gone);
    }

    #[test]
    fn an_event_that_is_held_back_stays_and_one_the_user_left_out_goes() {
        let day = TimeSpan::new(hour(0), hour(23)).unwrap();
        let in_calendar = |id: &str, calendar: &str| ImportedEvent {
            external_id: format!("event:{id}"),
            calendar: Some(calendar.into()),
            ..meeting(9)
        };
        let found = all(&[
            in_calendar("1", "me"),
            in_calendar("2", "class"),
            in_calendar("1", "class"),
        ]);
        let here = reconcile_events("google", vec![], &found, day);
        assert_eq!(found.calendars_in_use(&here[..1]), HashSet::from(["me".to_string()]));

        let mut next = EventImport {
            calendars: Some(HashSet::from(["me".to_string()])),
            ..all(&[])
        };
        let missing = next.missing(&here, day);
        assert_eq!(missing.len(), 1, "nobody asks about a calendar that isn't read");
        assert_eq!(missing[0].origin.external_id.as_deref(), Some("event:1"));
        next.kept.insert("event:1".into());
        let changed = reconcile_events("google", here.clone(), &next, day);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].details.calendar.as_deref(), Some("class"));
        assert!(changed[0].details.gone);

        // Half an answer says nothing about what's missing, but the user's choice still counts.
        next.complete = false;
        next.kept.clear();
        assert!(next.missing(&here, day).is_empty());
        assert_eq!(reconcile_events("google", here, &next, day).len(), 1);
    }

    #[test]
    fn an_event_takes_time_unless_it_is_free_all_day_or_the_user_says_otherwise() {
        let mut event = CalendarEvent::import("google", &meeting(9));
        assert_eq!(event.availability(), Availability::Busy);
        let free = ImportedEvent {
            availability: Availability::Free,
            ..meeting(9)
        };
        assert!(event.follow(&free));
        assert_eq!(event.availability(), Availability::Free);

        let say = |availability| CalendarEventChanges {
            availability,
            ..Default::default()
        };
        event.edit(say(Change::Set(Availability::Busy))).unwrap();
        event.follow(&free);
        assert_eq!(
            event.availability(),
            Availability::Busy,
            "an import keeps the user's answer"
        );
        event.edit(say(Change::Clear)).unwrap();
        assert_eq!(event.availability(), Availability::Free);

        let all_day = ImportedEvent {
            all_day: true,
            ..meeting(9)
        };
        let mut holiday = CalendarEvent::import("google", &all_day);
        assert_eq!(holiday.availability(), Availability::Free);
        holiday.edit(say(Change::Set(Availability::Busy))).unwrap();
        assert_eq!(holiday.availability(), Availability::Busy);
        assert_eq!(holiday.lose().unwrap().availability(), Availability::Free);
    }

    #[test]
    fn events_outside_the_window_are_neither_added_nor_lost() {
        let morning = TimeSpan::new(hour(0), hour(12)).unwrap();
        assert_eq!(reconcile_events("google", vec![], &all(&[meeting(14)]), morning), []);
        let later = CalendarEvent::import("google", &meeting(14));
        assert_eq!(reconcile_events("google", vec![later], &all(&[]), morning), []);
    }

    #[test]
    fn an_imported_event_is_moved_in_its_calendar() {
        let mut event = CalendarEvent::import("google", &meeting(9));
        for changes in [
            CalendarEventChanges {
                start: Some(hour(10)),
                ..Default::default()
            },
            CalendarEventChanges {
                location: Change::Clear,
                ..Default::default()
            },
        ] {
            let err = event.edit(changes).unwrap_err().to_string();
            assert!(err.contains("comes from google"), "{err}");
        }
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
