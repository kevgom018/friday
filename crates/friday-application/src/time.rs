//! Between the local times people (and models) write and the UTC instants Friday stores.
//!
//! Events are instants. Task due dates and goal target dates are calendar dates with no
//! zone, so they need no conversion (`friday_domain::work::DueDate`).

use std::time::Duration;

use anyhow::{Result, bail};
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeDelta, TimeZone, Utc};
use friday_domain::work::{DueDate, parse_date, parse_naive_datetime};
use tokio::time::{Instant, sleep};

use crate::ports::Clock;

/// Timers stand still while the computer sleeps, so the clock is looked at this often.
pub const LOOK_AT_THE_CLOCK: Duration = Duration::from_secs(10 * 60);

/// Waits this long by the clock, so time that the computer slept counts too.
pub async fn wait_by_the_clock(clock: &dyn Clock, wait: Duration) {
    wait_looking_every(LOOK_AT_THE_CLOCK, clock, wait).await;
}

async fn wait_looking_every(look: Duration, clock: &dyn Clock, wait: Duration) {
    let (began, timer) = (clock.now().instant(), Instant::now());
    loop {
        // The clock can also be set back. Then the timer decides.
        let by_clock = (clock.now().instant() - began).to_std().unwrap_or_default();
        let left = wait.saturating_sub(by_clock.max(timer.elapsed()));
        if left.is_zero() {
            return;
        }
        sleep(left.min(look)).await;
    }
}

/// Accepts RFC 3339 (`2027-01-15T09:00:00-04:00`), a local date-time
/// (`2027-01-15T09:00`, `2027-01-15 09:00`, with or without seconds), or a bare date
/// (local midnight). Returns the instant in UTC.
pub fn parse_local_datetime(text: &str) -> Result<DateTime<Utc>> {
    let text = text.trim();
    if let Ok(instant) = DateTime::parse_from_rfc3339(text) {
        return Ok(instant.with_timezone(&Utc));
    }
    // What `to_local` writes (and so what the model sends back): an offset, no seconds.
    if let Ok(instant) = DateTime::parse_from_str(text, "%Y-%m-%dT%H:%M%:z") {
        return Ok(instant.with_timezone(&Utc));
    }
    if let Ok(date) = parse_date(text) {
        return Ok(start_of(date));
    }
    let Some(naive) = parse_naive_datetime(text) else {
        bail!("`{text}` is not a date-time; use YYYY-MM-DDTHH:MM (local time) or RFC 3339");
    };
    match Local.from_local_datetime(&naive).earliest() {
        Some(local) => Ok(local.with_timezone(&Utc)),
        None => bail!("`{text}` does not exist in the local time zone (a daylight-saving gap)"),
    }
}

/// An instant as local time with its offset, for showing to the model or the user.
pub fn to_local(instant: DateTime<Utc>) -> String {
    instant.with_timezone(&Local).format("%Y-%m-%dT%H:%M%:z").to_string()
}

/// An instant as a due date in the user's calendar.
pub fn to_due(instant: DateTime<Utc>) -> DueDate {
    DueDate::Time(instant.with_timezone(&Local).naive_local())
}

/// When a day begins here. That's midnight, except where the clocks skip it.
pub fn start_of(day: NaiveDate) -> DateTime<Utc> {
    let midnight = day.and_time(NaiveTime::MIN);
    let begins = (0..4).find_map(|hour| {
        Local
            .from_local_datetime(&(midnight + TimeDelta::hours(hour)))
            .earliest()
    });
    begins.map_or_else(|| midnight.and_utc(), |local| local.with_timezone(&Utc))
}

/// The start of the local day `now` falls on.
pub fn local_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    start_of(now.with_timezone(&Local).date_naive())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use friday_domain::Timestamp;

    use super::*;

    /// Says these times, one after another, and then the last one again and again.
    struct Says(Mutex<Vec<i64>>);

    impl Clock for Says {
        fn now(&self) -> Timestamp {
            let mut minutes = self.0.lock().unwrap();
            let now = if minutes.len() > 1 {
                minutes.remove(0)
            } else {
                minutes[0]
            };
            Timestamp::new(DateTime::UNIX_EPOCH + TimeDelta::minutes(now))
        }
    }

    #[tokio::test]
    async fn time_that_the_computer_slept_counts_and_a_clock_set_back_doesnt() {
        let (look, soon) = (Duration::from_millis(5), Duration::from_secs(10));
        let half_an_hour = Duration::from_secs(30 * 60);
        // It began at 100, and slept from 101 to 500.
        let slept = Says(Mutex::new(vec![100, 100, 101, 500]));
        let waited = wait_looking_every(look, &slept, half_an_hour);
        tokio::time::timeout(soon, waited).await.unwrap();

        let set_back = Says(Mutex::new(vec![100, 40]));
        let began = Instant::now();
        let waited = wait_looking_every(look, &set_back, 4 * look);
        tokio::time::timeout(soon, waited).await.unwrap();
        assert!(began.elapsed() >= 4 * look);
    }

    #[test]
    fn datetimes_in_several_shapes() {
        let utc = parse_local_datetime("2027-01-15T09:00:00-04:00").unwrap();
        assert_eq!(utc.to_rfc3339(), "2027-01-15T13:00:00+00:00");
        let local = Local.with_ymd_and_hms(2027, 1, 15, 9, 30, 0).unwrap();
        assert_eq!(parse_local_datetime("2027-01-15T09:30").unwrap(), local);
        assert_eq!(parse_local_datetime("2027-01-15 09:30").unwrap(), local);
        assert!(parse_local_datetime("next friday").is_err());
        // What to_local writes parses back to the same instant.
        assert_eq!(parse_local_datetime(&to_local(utc)).unwrap(), utc);
    }
}
