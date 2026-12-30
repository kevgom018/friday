//! Between the local times people (and models) write and the UTC instants Friday stores.
//!
//! Events are instants. Task due dates and goal target dates are calendar dates with no
//! zone, so they need no conversion (`friday_domain::work::DueDate`).

use anyhow::{Result, bail};
use chrono::{DateTime, Local, NaiveTime, TimeZone, Utc};
use friday_domain::work::{parse_date, parse_naive_datetime};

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
    let naive = parse_naive_datetime(text).or_else(|| parse_date(text).ok().map(|date| date.and_time(NaiveTime::MIN)));
    let Some(naive) = naive else {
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

/// The start of the local day `now` falls on.
pub fn local_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    let midnight = now.with_timezone(&Local).date_naive().and_time(NaiveTime::MIN);
    match Local.from_local_datetime(&midnight).earliest() {
        Some(local) => local.with_timezone(&Utc),
        None => now,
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
        assert_eq!(parse_local_datetime(&to_local(utc)).unwrap(), utc);
    }
}
