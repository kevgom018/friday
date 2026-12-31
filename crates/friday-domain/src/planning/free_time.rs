//! Where in each day there's room for work.

use chrono::{DateTime, Datelike, NaiveDate, TimeDelta, TimeZone, Utc};

use super::clock::{Pick, between, day_of, instant};
use super::preferences::Preferences;
use crate::schedule::{Availability, CalendarEvent, Routine, TimeSpan};

/// What work has to be planned around.
#[derive(Debug, Clone, Copy, Default)]
pub struct Commitments<'a> {
    pub events: &'a [CalendarEvent],
    pub routines: &'a [Routine],
    /// Blocks that stay where they are.
    pub blocks: &'a [TimeSpan],
    /// When the user would rather not work.
    pub unwanted: &'a [TimeSpan],
}

impl Commitments<'_> {
    /// Every stretch of time in `window` that's taken, in order. They may overlap: the same
    /// class can be in two calendars.
    pub fn taken<Z: TimeZone>(&self, zone: &Z, window: TimeSpan) -> Vec<TimeSpan> {
        let busy = self
            .events
            .iter()
            .filter(|event| event.availability() == Availability::Busy);
        let mut taken: Vec<_> = busy
            .map(|event| event.span)
            .chain(self.blocks.iter().chain(self.unwanted).copied())
            .collect();
        // One that began the evening before can reach into the first day.
        let first = day_of(zone, window.start()) - TimeDelta::days(1);
        for day in days(first, day_of(zone, window.end())) {
            let today = self
                .routines
                .iter()
                .filter(|routine| routine.active && routine.days.includes(day.weekday()));
            taken.extend(today.filter_map(|routine| {
                let (start, end) = between(day, routine.start.time(), routine.end.time());
                TimeSpan::new(instant(zone, start, Pick::First), instant(zone, end, Pick::Last)).ok()
            }));
        }
        taken.retain(|span| span.overlaps(window));
        taken.sort_by_key(|span| (span.start(), span.end()));
        taken
    }
}

/// A day with the stretches in which work can be planned, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeDay {
    pub date: NaiveDate,
    pub free: Vec<TimeSpan>,
    /// Minutes of work that's there already.
    pub planned: u32,
}

impl FreeDay {
    /// Minutes in which work could still be planned, up to the daily limit.
    pub fn room(&self, preferences: &Preferences) -> u32 {
        let free: i64 = self.free.iter().map(|span| span.length().num_minutes()).sum();
        let limit = preferences.daily_limit.saturating_sub(self.planned);
        limit.min(u32::try_from(free).unwrap_or(limit))
    }
}

/// The days in `window`: the study hours, minus what's taken. Hours that go on past midnight
/// belong to the day on which they begin.
pub fn free_days<Z: TimeZone>(
    zone: &Z,
    preferences: &Preferences,
    commitments: Commitments<'_>,
    window: TimeSpan,
) -> Vec<FreeDay> {
    let taken = commitments.taken(zone, window);
    let pause = preferences.pause();
    // A block that's there already gets its break, too.
    let blocks = commitments.blocks.iter();
    let breaks = blocks.filter_map(|block| TimeSpan::new(block.start() - pause, block.end() + pause).ok());
    let mut taken: Vec<_> = taken.into_iter().chain(breaks).collect();
    taken.sort_by_key(|span| span.start());

    let first = day_of(zone, window.start()) - TimeDelta::days(1);
    let mut free_days = Vec::new();
    for date in days(first, day_of(zone, window.end())) {
        let Some(hours) = preferences.hours_on(date.weekday()) else {
            continue;
        };
        let (start, end) = between(date, hours.start(), hours.end());
        let start = instant(zone, start, Pick::Last).max(window.start());
        let end = instant(zone, end, Pick::First).min(window.end());
        let Ok(hours) = TimeSpan::new(start, end) else {
            continue; // not in the window
        };
        let blocks = commitments.blocks.iter();
        let there = blocks.filter(|block| day_of(zone, block.start()) == date);
        free_days.push(FreeDay {
            date,
            free: without(hours, &taken),
            planned: there
                .map(|block| u32::try_from(block.length().num_minutes()).unwrap_or(0))
                .sum(),
        });
    }
    free_days
}

/// What's left of `span`. `taken` is in order.
fn without(span: TimeSpan, taken: &[TimeSpan]) -> Vec<TimeSpan> {
    let mut left = Vec::new();
    let mut from: DateTime<Utc> = span.start();
    for taken in taken.iter().filter(|taken| taken.overlaps(span)) {
        left.extend(TimeSpan::new(from, taken.start()).ok());
        from = from.max(taken.end());
    }
    left.extend(TimeSpan::new(from, span.end()).ok());
    left
}

pub(super) fn days(first: NaiveDate, last: NaiveDate) -> impl Iterator<Item = NaiveDate> {
    first.iter_days().take_while(move |day| *day <= last)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono_tz::America::{New_York, Puerto_Rico};
    use chrono_tz::Tz;

    use super::*;
    use crate::schedule::{CalendarEventChanges, ClockTime, RoutineChanges, Weekdays};
    use crate::shared::{Change, Title};

    fn at(zone: Tz, text: &str) -> DateTime<Utc> {
        let naive = crate::work::parse_naive_datetime(text).unwrap();
        zone.from_local_datetime(&naive).single().unwrap().with_timezone(&Utc)
    }

    fn span(zone: Tz, start: &str, end: &str) -> TimeSpan {
        TimeSpan::new(at(zone, start), at(zone, end)).unwrap()
    }

    fn event(span: TimeSpan) -> CalendarEventChanges {
        CalendarEventChanges {
            title: Some(Title::new("Class").unwrap()),
            start: Some(span.start()),
            end: Some(span.end()),
            ..Default::default()
        }
    }

    fn routine(days: &[&str], start: &str, end: &str) -> Routine {
        Routine::create(RoutineChanges {
            title: Some(Title::new("Routine").unwrap()),
            days: Some(Weekdays::new(days).unwrap()),
            start: Some(ClockTime::parse(start).unwrap()),
            end: Some(ClockTime::parse(end).unwrap()),
            ..Default::default()
        })
        .unwrap()
    }

    fn hours(text: &str) -> Preferences {
        Preferences::new(text, &BTreeMap::new(), [90, 30, 15, 180], 0).unwrap()
    }

    fn free(zone: Tz, hours: &Preferences, commitments: Commitments<'_>, window: TimeSpan) -> Vec<String> {
        let days = free_days(&zone, hours, commitments, window);
        let show = |at: DateTime<Utc>| at.with_timezone(&zone).format("%d %H:%M").to_string();
        days.iter()
            .flat_map(|day| &day.free)
            .map(|span| format!("{} to {}", show(span.start()), show(span.end())))
            .collect()
    }

    #[test]
    fn work_goes_around_events_routines_and_blocks() {
        let zone = Puerto_Rico;
        let day = span(zone, "2027-01-11T00:00", "2027-01-12T00:00");
        // Twice, as it's in two calendars.
        let class = span(zone, "2027-01-11T13:00", "2027-01-11T14:30");
        let again = span(zone, "2027-01-11T13:00", "2027-01-11T14:00");
        let events = [
            CalendarEvent::create(event(class)).unwrap(),
            CalendarEvent::create(event(again)).unwrap(),
            CalendarEvent::create(CalendarEventChanges {
                availability: Change::Set(Availability::Free),
                ..event(span(zone, "2027-01-11T10:00", "2027-01-11T11:00"))
            })
            .unwrap(),
            CalendarEvent::create(CalendarEventChanges {
                all_day: Some(true),
                ..event(day)
            })
            .unwrap(),
        ];
        let routines = [routine(&["mon"], "18:00", "19:00"), routine(&["tue"], "9:00", "17:00")];
        let blocks = [span(zone, "2027-01-11T20:00", "2027-01-11T20:30")];
        let commitments = Commitments {
            events: &events,
            routines: &routines,
            blocks: &blocks,
            unwanted: &[],
        };
        let preferences = hours("09:00-21:00");
        assert_eq!(
            free(zone, &preferences, commitments, day),
            [
                "11 09:00 to 11 13:00",
                "11 14:30 to 11 18:00",
                "11 19:00 to 11 19:45",
                "11 20:45 to 11 21:00",
            ]
        );
        let monday = &free_days(&zone, &preferences, commitments, day)[0];
        assert_eq!((monday.planned, monday.room(&preferences)), (30, 150));
    }

    #[test]
    fn sleep_past_midnight_takes_both_days() {
        let zone = Puerto_Rico;
        let sleep = [routine(&["sun", "mon"], "23:00", "7:00")];
        let commitments = Commitments {
            routines: &sleep,
            ..Default::default()
        };
        let monday = span(zone, "2027-01-11T00:00", "2027-01-12T00:00");
        // Study hours that go on past midnight count for the day they begin on.
        assert_eq!(
            free(zone, &hours("06:00-02:00"), commitments, monday),
            ["11 07:00 to 11 23:00"]
        );
    }

    #[test]
    fn the_clocks_can_change_during_a_routine_or_the_study_hours() {
        let zone = New_York;
        let sleep = [routine(&["sat"], "23:00", "7:00")];
        let commitments = Commitments {
            routines: &sleep,
            ..Default::default()
        };
        // On March 14, 2027 the clocks go from 02:00 to 03:00; on November 7, from 02:00 to 01:00.
        for (from, to, hours_asleep) in [("2027-03-13", "2027-03-15", 7), ("2027-11-06", "2027-11-08", 9)] {
            let window = span(zone, &format!("{from}T12:00"), &format!("{to}T00:00"));
            let night = commitments.taken(&zone, window)[0];
            assert_eq!(night.length(), TimeDelta::hours(hours_asleep));
        }
        let night = span(zone, "2027-03-14T00:00", "2027-03-15T00:00");
        assert_eq!(
            free(zone, &hours("02:30-04:00"), Commitments::default(), night),
            ["14 03:00 to 14 04:00"],
            "a time that doesn't exist becomes the first that does"
        );
    }

    #[test]
    fn the_window_cuts_the_first_and_last_days() {
        let zone = Puerto_Rico;
        let window = span(zone, "2027-01-11T15:10", "2027-01-12T10:00");
        assert_eq!(
            free(zone, &hours("09:00-21:00"), Commitments::default(), window),
            ["11 15:10 to 11 21:00", "12 09:00 to 12 10:00"]
        );
    }
}
