//! When and how the user likes to work.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, NaiveTime, TimeDelta, Weekday};

use super::plan::Limits;
use crate::schedule::{ClockTime, short_name};

/// The part of a day in which work may be planned, such as `09:00-21:00`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hours {
    start: ClockTime,
    /// Not after `start` means that it's on the next day.
    end: ClockTime,
}

impl Hours {
    /// `None` for `off`.
    pub fn parse(text: &str) -> Result<Option<Self>> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("off") {
            return Ok(None);
        }
        let (start, end) = text
            .split_once(['-', '–'])
            .with_context(|| format!("`{text}` should be hours such as 09:00-21:00, or off"))?;
        let (start, end) = (ClockTime::parse(start)?, ClockTime::parse(end)?);
        if start == end {
            bail!("`{text}` begins and ends at the same time");
        }
        Ok(Some(Self { start, end }))
    }

    pub fn start(self) -> NaiveTime {
        self.start.time()
    }

    pub fn end(self) -> NaiveTime {
        self.end.time()
    }
}

impl fmt::Display for Hours {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.start, self.end)
    }
}

/// Preferences that make sense together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    /// From Monday. `None` for a day off.
    hours: [Option<Hours>; 7],
    pub longest_block: u32,
    pub shortest_block: u32,
    pub pause: u32,
    pub daily_limit: u32,
    pub buffer_hours: u32,
}

const DAY: u32 = 24 * 60;

impl Preferences {
    /// Everything is in minutes, except for the buffer.
    pub fn new(
        usual: &str,
        days: &BTreeMap<String, String>,
        [longest_block, shortest_block, pause, daily_limit]: [u32; 4],
        buffer_hours: u32,
    ) -> Result<Self> {
        let mut hours = [Hours::parse(usual).context("study_hours")?; 7];
        for (name, text) in days {
            hours[weekday(name)?.num_days_from_monday() as usize] = Hours::parse(text).with_context(|| name.clone())?;
        }
        if !(5..=DAY).contains(&shortest_block) {
            bail!("the shortest block must be at least 5 minutes");
        }
        if !(shortest_block..=DAY).contains(&longest_block) {
            bail!("the longest block can't be shorter than the shortest one ({shortest_block} minutes)");
        }
        if pause > 4 * 60 {
            bail!("a break can't be longer than 4 hours");
        }
        if !(shortest_block..=DAY).contains(&daily_limit) {
            bail!("the daily limit must have room for the shortest block ({shortest_block} minutes)");
        }
        if buffer_hours > 14 * 24 {
            bail!("the buffer before a deadline can't be longer than 14 days");
        }
        Ok(Self {
            hours,
            longest_block,
            shortest_block,
            pause,
            daily_limit,
            buffer_hours,
        })
    }

    /// With what the user allowed for one plan.
    pub fn with(&self, limits: Limits) -> Self {
        let mut allowed = self.clone();
        let least = self.shortest_block;
        allowed.daily_limit = limits.daily_minutes.unwrap_or(self.daily_limit).clamp(least, DAY);
        allowed.buffer_hours = limits.buffer_hours.unwrap_or(self.buffer_hours);
        allowed
    }

    pub fn hours_on(&self, day: Weekday) -> Option<Hours> {
        self.hours[day.num_days_from_monday() as usize]
    }

    pub fn buffer(&self) -> TimeDelta {
        TimeDelta::hours(i64::from(self.buffer_hours))
    }

    pub fn pause(&self) -> TimeDelta {
        TimeDelta::minutes(i64::from(self.pause))
    }
}

/// Reads `sat`, `Saturday`...
pub fn weekday(name: &str) -> Result<Weekday> {
    // Every weekday, by way of a week that begins on a Monday.
    let monday = NaiveDate::from_isoywd_opt(2027, 1, Weekday::Mon).unwrap_or_default();
    let short: String = name.trim().to_lowercase().chars().take(3).collect();
    let mut week = monday.iter_days().take(7).map(|day| chrono::Datelike::weekday(&day));
    week.find(|day| short_name(*day) == short)
        .with_context(|| format!("`{name}` is not a weekday; use mon, tue, wed, thu, fri, sat or sun"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(usual: &str, days: &[(&str, &str)], minutes: [u32; 4], buffer: u32) -> Result<Preferences> {
        let days = days.iter().map(|(day, hours)| (day.to_string(), hours.to_string()));
        Preferences::new(usual, &days.collect(), minutes, buffer)
    }

    #[test]
    fn some_days_can_be_different() {
        let days = [("Sat", "10:00-14:00"), ("sun", "off"), ("fri", "22:00-01:00")];
        let preferences = new("09:00-21:00", &days, [90, 30, 15, 180], 24).unwrap();
        let on = |day| preferences.hours_on(day).map(|hours| hours.to_string());
        assert_eq!(on(Weekday::Mon).as_deref(), Some("09:00-21:00"));
        assert_eq!(on(Weekday::Fri).as_deref(), Some("22:00-01:00"));
        assert_eq!(on(Weekday::Sat).as_deref(), Some("10:00-14:00"));
        assert_eq!(on(Weekday::Sun), None);
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let good = [90, 30, 15, 180];
        assert!(new("nine to five", &[], good, 24).is_err());
        assert!(new("09:00-09:00", &[], good, 24).is_err());
        assert!(new("09:00-21:00", &[("someday", "off")], good, 24).is_err());
        assert!(new("09:00-21:00", &[], [20, 30, 15, 180], 24).is_err());
        assert!(new("09:00-21:00", &[], [90, 0, 15, 180], 24).is_err());
        assert!(new("09:00-21:00", &[], [90, 30, 15, 20], 24).is_err());
        assert!(new("09:00-21:00", &[], [90, 30, 500, 180], 24).is_err());
        assert!(new("09:00-21:00", &[], good, 9999).is_err());
    }
}
