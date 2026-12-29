//! Turning the dates and times people (and models) write into what the database stores.
//!
//! Events are instants, stored in UTC. Task due dates and goal target dates are
//! calendar dates (or a local time) in the user's time zone, stored as written once
//! validated. Results going back to the model use local time with the UTC offset.

use anyhow::{Result, bail};
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};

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
    let naive =
        parse_naive_datetime(text).or_else(|| parse_local_date(text).ok().map(|date| date.and_time(NaiveTime::MIN)));
    let Some(naive) = naive else {
        bail!("`{text}` is not a date-time; use YYYY-MM-DDTHH:MM (local time) or RFC 3339");
    };
    match Local.from_local_datetime(&naive).earliest() {
        Some(local) => Ok(local.with_timezone(&Utc)),
        None => bail!("`{text}` does not exist in the local time zone (a daylight-saving gap)"),
    }
}

pub fn parse_local_date(text: &str) -> Result<NaiveDate> {
    match NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d") {
        Ok(date) => Ok(date),
        Err(_) => bail!("`{text}` is not a date; use YYYY-MM-DD"),
    }
}

/// A due date: `YYYY-MM-DD`, or a local `YYYY-MM-DDTHH:MM`. Returns the normalized text.
pub fn parse_local_due(text: &str) -> Result<String> {
    let text = text.trim();
    if let Ok(date) = parse_local_date(text) {
        return Ok(date.format("%Y-%m-%d").to_string());
    }
    if let Some(naive) = parse_naive_datetime(text) {
        return Ok(naive.format("%Y-%m-%dT%H:%M").to_string());
    }
    bail!("`{text}` is not a due date; use YYYY-MM-DD or YYYY-MM-DDTHH:MM (local time)")
}

/// An instant as local time with its offset, for showing to the model or the user.
pub fn to_local(instant: &DateTime<Utc>) -> String {
    instant.with_timezone(&Local).format("%Y-%m-%dT%H:%M%:z").to_string()
}

fn parse_naive_datetime(text: &str) -> Option<NaiveDateTime> {
    [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ]
    .iter()
    .find_map(|format| NaiveDateTime::parse_from_str(text, format).ok())
}

/// `HH:MM`, 24-hour.
pub(crate) fn parse_clock(text: &str) -> Result<String> {
    match NaiveTime::parse_from_str(text.trim(), "%H:%M") {
        Ok(time) => Ok(time.format("%H:%M").to_string()),
        Err(_) => bail!("`{text}` is not a time; use HH:MM (24-hour)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datetimes_in_several_shapes() {
        let utc = parse_local_datetime("2027-01-15T09:00:00-04:00").unwrap();
        assert_eq!(utc.to_rfc3339(), "2027-01-15T13:00:00+00:00");
        let local = Local.with_ymd_and_hms(2027, 1, 15, 9, 30, 0).unwrap();
        assert_eq!(parse_local_datetime("2027-01-15T09:30").unwrap(), local);
        assert_eq!(parse_local_datetime("2027-01-15 09:30").unwrap(), local);
        assert!(parse_local_datetime("next friday").is_err());
        // What to_local writes parses back to the same instant.
        assert_eq!(parse_local_datetime(&to_local(&utc)).unwrap(), utc);
    }

    #[test]
    fn due_dates_normalize() {
        assert_eq!(parse_local_due("2027-01-15").unwrap(), "2027-01-15");
        assert_eq!(parse_local_due("2027-01-15 23:59").unwrap(), "2027-01-15T23:59");
        assert!(parse_local_due("tomorrow").is_err());
        assert_eq!(parse_clock("7:05").unwrap(), "07:05");
        assert!(parse_clock("25:00").is_err());
    }
}
