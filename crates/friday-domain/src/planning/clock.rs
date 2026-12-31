//! From the time a clock on the wall shows to the instant it is. Twice a year in many places
//! the clocks skip an hour or show one twice.

use chrono::{DateTime, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};

/// When the clocks show the same time twice, which one is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    First,
    Last,
}

/// A time that the clocks skip counts as the moment they skip to.
pub fn instant<Z: TimeZone>(zone: &Z, at: NaiveDateTime, pick: Pick) -> DateTime<Utc> {
    // Clocks skip an hour, or a whole day where the date line moved.
    let later = (0..=26 * 4).map(|quarters| at + TimeDelta::minutes(15 * quarters));
    for at in later {
        match zone.from_local_datetime(&at) {
            LocalResult::Single(only) => return only.with_timezone(&Utc),
            LocalResult::Ambiguous(first, last) => {
                let picked = if pick == Pick::First { first } else { last };
                return picked.with_timezone(&Utc);
            }
            LocalResult::None => {}
        }
    }
    at.and_utc()
}

pub fn day_of<Z: TimeZone>(zone: &Z, at: DateTime<Utc>) -> NaiveDate {
    at.with_timezone(zone).date_naive()
}

/// From one time of day to another. An end that isn't after the start is on the next day.
pub fn between(day: NaiveDate, start: NaiveTime, end: NaiveTime) -> (NaiveDateTime, NaiveDateTime) {
    let ends_on = if end > start { day } else { day + TimeDelta::days(1) };
    (day.and_time(start), ends_on.and_time(end))
}
