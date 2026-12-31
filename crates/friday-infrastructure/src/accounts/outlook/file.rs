//! Reads a calendar's file (iCalendar, RFC 5545), as Outlook publishes it. Unlike a calendar
//! service, the file says how an event repeats, and the occurrences have to be worked out here.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};
use rrule::{RRule, RRuleSet, Tz, Unvalidated};

use crate::accounts::items::{EventItem, LONGEST_DESCRIPTION, MOST_EVENTS, one_line};

/// Of one repeating event, within the window. Every day for half a year is 210.
const MOST_OCCURRENCES: u16 = 1000;
/// Events are two levels deep, and their alarms three.
const DEEPEST: usize = 10;

pub struct Found {
    pub events: Vec<EventItem>,
    /// Whether everything in the window was understood, so that what's missing is really gone.
    pub complete: bool,
}

/// The events in `window`, each occurrence on its own.
pub fn read(file: &str, window: Range<DateTime<Utc>>) -> Result<Found> {
    let calendar = Component::parse(file).context("Outlook's answer broke off, or wasn't a calendar")?;
    let zones = Zones::of(&calendar);
    let mut found = Found {
        events: Vec::new(),
        complete: true,
    };
    let (changed, planned): (Vec<_>, Vec<_>) = calendar
        .inside("VEVENT")
        .partition(|event| event.line("RECURRENCE-ID").is_some());

    // An occurrence with changes of its own comes as another event, which takes its place.
    let mut replaced = HashSet::new();
    for event in changed {
        let Some(mut item) = Planned::read(event, &zones) else {
            found.complete = false;
            continue;
        };
        let Some(instead_of) = event.line("RECURRENCE-ID").and_then(|line| zones.when(line)) else {
            found.complete = false;
            continue;
        };
        item.id = occurrence_id(&item.id, &instead_of);
        replaced.insert(item.id.clone());
        found.events.extend(item.on(&item.start, &window));
    }
    for event in planned {
        let Some(item) = Planned::read(event, &zones) else {
            found.complete = false;
            continue;
        };
        let Some(rule) = event.line("RRULE") else {
            found.events.extend(item.on(&item.start, &window));
            continue;
        };
        let Some((starts, all)) = item.occurrences(&rule.value, &zones, &window) else {
            found.complete = false;
            continue;
        };
        found.complete &= all;
        let skipped: HashSet<_> = event
            .lines("EXDATE")
            .flat_map(|line| zones.each(line))
            .map(|when| occurrence_id(&item.id, &when))
            .collect();
        for start in starts {
            let id = occurrence_id(&item.id, &start);
            if !skipped.contains(&id) && !replaced.contains(&id) {
                let occurrence = item.on(&start, &window);
                found.events.extend(occurrence.map(|event| EventItem {
                    external_id: id,
                    ..event
                }));
            }
        }
    }
    if found.events.len() > MOST_EVENTS {
        found.events.truncate(MOST_EVENTS);
        found.complete = false;
    }
    Ok(found)
}

/// Named after when it was planned, so one that's moved is still the same.
fn occurrence_id(event: &str, planned: &When) -> String {
    match planned.all_day {
        true => format!("{event}:{}", planned.at.date()),
        false => format!("{event}:{}", planned.instant.format("%Y%m%dT%H%M%SZ")),
    }
}

/// `NAME;PARAMETER=value:value`
struct Line {
    name: String,
    parameters: Vec<(String, String)>,
    value: String,
}

impl Line {
    fn parse(text: &str) -> Option<Self> {
        let mut quoted = false;
        let mut parts = Vec::new();
        let mut begins = 0;
        for (at, c) in text.char_indices() {
            match c {
                '"' => quoted = !quoted,
                ';' if !quoted => {
                    parts.push(&text[begins..at]);
                    begins = at + 1;
                }
                ':' if !quoted => {
                    parts.push(&text[begins..at]);
                    let mut parts = parts.into_iter();
                    return Some(Self {
                        name: parts.next()?.to_ascii_uppercase(),
                        parameters: parts
                            .filter_map(|part| part.split_once('='))
                            .map(|(name, value)| (name.to_ascii_uppercase(), value.trim_matches('"').to_string()))
                            .collect(),
                        value: text[at + 1..].to_string(),
                    });
                }
                _ => {}
            }
        }
        None
    }

    fn parameter(&self, wanted: &str) -> Option<&str> {
        let mut all = self.parameters.iter();
        all.find(|(name, _)| name == wanted).map(|(_, value)| value.as_str())
    }

    fn text(&self) -> String {
        let mut text = String::new();
        let mut escaped = false;
        for c in self.value.chars() {
            match c {
                '\\' if !escaped => {
                    escaped = true;
                    continue;
                }
                'n' | 'N' if escaped => text.push('\n'),
                c => text.push(c),
            }
            escaped = false;
        }
        text
    }
}

/// What's between a `BEGIN` and its `END`.
#[derive(Default)]
struct Component {
    name: String,
    lines: Vec<Line>,
    inside: Vec<Component>,
}

impl Component {
    /// `None` if it isn't a whole calendar.
    fn parse(file: &str) -> Option<Self> {
        // Long lines go on in the next one, after a space.
        let mut lines: Vec<String> = Vec::new();
        for line in file.trim_start_matches('\u{feff}').lines() {
            match (line.strip_prefix([' ', '\t']), lines.last_mut()) {
                (Some(rest), Some(last)) => last.push_str(rest),
                _ => lines.push(line.to_string()),
            }
        }
        let mut open: Vec<Self> = Vec::new();
        for line in lines.iter().filter_map(|line| Line::parse(line)) {
            match line.name.as_str() {
                "BEGIN" if open.len() < DEEPEST => open.push(Self {
                    name: line.value.trim().to_ascii_uppercase(),
                    ..Self::default()
                }),
                "BEGIN" => return None,
                "END" => {
                    let done = open.pop()?;
                    match open.last_mut() {
                        Some(outer) => outer.inside.push(done),
                        None => return (done.name == "VCALENDAR").then_some(done),
                    }
                }
                _ => open.last_mut()?.lines.push(line),
            }
        }
        None
    }

    fn inside(&self, wanted: &str) -> impl Iterator<Item = &Self> {
        self.inside.iter().filter(move |component| component.name == wanted)
    }

    fn lines(&self, wanted: &str) -> impl Iterator<Item = &Line> {
        self.lines.iter().filter(move |line| line.name == wanted)
    }

    fn line(&self, wanted: &str) -> Option<&Line> {
        self.lines(wanted).next()
    }

    fn text(&self, wanted: &str) -> String {
        self.line(wanted).map(Line::text).unwrap_or_default()
    }
}

/// A date, or a time in some zone.
#[derive(Clone, PartialEq)]
struct When {
    /// As its own clock shows it.
    at: NaiveDateTime,
    all_day: bool,
    zone: Zone,
    instant: DateTime<Utc>,
}

#[derive(Clone, PartialEq)]
enum Zone {
    Utc,
    /// One that the file describes.
    Named(String),
    /// Wherever the user is.
    Here,
}

fn parse_time(text: &str) -> Option<NaiveDateTime> {
    match text.len() {
        8 => Some(NaiveDate::parse_from_str(text, "%Y%m%d").ok()?.and_time(NaiveTime::MIN)),
        _ => NaiveDateTime::parse_from_str(text, "%Y%m%dT%H%M%S").ok(),
    }
}

/// The clocks of a place: how far each time of the year is from UTC. The file describes the zones
/// it uses, which matters because Outlook calls them by names that only Windows knows.
struct Clock {
    /// When its hour begins, for the first time.
    from: NaiveDateTime,
    rule: Option<String>,
    until: Option<NaiveDateTime>,
    /// In seconds.
    offset: i64,
}

impl Clock {
    fn read(described: &Component) -> Option<Self> {
        let offset = described.line("TZOFFSETTO")?.value.trim();
        let (sign, digits) = match offset.strip_prefix('-') {
            Some(digits) => (-1, digits),
            None => (1, offset.trim_start_matches('+')),
        };
        let part = |at: usize| digits.get(at..at + 2).and_then(|two| two.parse::<i64>().ok());
        let seconds = part(0)? * 3600 + part(2)? * 60 + part(4).unwrap_or(0);
        let rule = described.line("RRULE").map(|line| without_until(&line.value));
        let (rule, until) = rule.map_or((None, None), |(rule, until)| (Some(rule), until));
        Some(Self {
            from: parse_time(described.line("DTSTART")?.value.trim())?,
            rule,
            until: until.and_then(|until| parse_time(until.trim_end_matches('Z'))),
            offset: sign * seconds,
        })
    }

    /// The last time that this clock was set, up to `at`.
    fn set_before(&self, at: NaiveDateTime) -> Option<NaiveDateTime> {
        if self.from > at {
            return None;
        }
        let Some(rule) = &self.rule else {
            return Some(self.from);
        };
        // These begin in 1601, and only the last ones matter.
        let year = self.from.year().max(at.year() - 2);
        let from = self.from.with_year(year).unwrap_or(self.from);
        let last = |(starts, _): (Vec<NaiveDateTime>, bool)| {
            let mut starts = starts.into_iter().rev();
            starts.find(|start| self.until.is_none_or(|until| *start <= until))
        };
        repeat(from, rule, from, at).and_then(last).or(Some(self.from))
    }
}

struct Zones(HashMap<String, Vec<Clock>>);

impl Zones {
    fn of(calendar: &Component) -> Self {
        let zones = calendar.inside("VTIMEZONE").filter_map(|zone| {
            let clocks: Vec<_> = zone.inside.iter().filter_map(Clock::read).collect();
            (!clocks.is_empty()).then(|| (zone.text("TZID"), clocks))
        });
        Self(zones.collect())
    }

    fn instant(&self, at: NaiveDateTime, zone: &Zone) -> DateTime<Utc> {
        let clocks = match zone {
            Zone::Utc => return at.and_utc(),
            Zone::Named(name) => self.0.get(name),
            Zone::Here => None,
        };
        let Some(clocks) = clocks else {
            let here = Local.from_local_datetime(&at).earliest();
            return here.map_or_else(|| at.and_utc(), |here| here.with_timezone(&Utc));
        };
        let set = clocks.iter().filter_map(|clock| Some((clock.set_before(at)?, clock)));
        let now = set.max_by_key(|(set, _)| *set).map(|(_, clock)| clock);
        let offset = now.or(clocks.first()).map_or(0, |clock| clock.offset);
        at.and_utc() - TimeDelta::seconds(offset)
    }

    fn at(&self, at: NaiveDateTime, all_day: bool, zone: Zone) -> When {
        let zone = if all_day { Zone::Here } else { zone };
        When {
            at,
            all_day,
            instant: self.instant(at, &zone),
            zone,
        }
    }

    fn when(&self, line: &Line) -> Option<When> {
        self.each(line).next()
    }

    /// `EXDATE` can have several, with commas.
    fn each<'a>(&'a self, line: &'a Line) -> impl Iterator<Item = When> + 'a {
        line.value.split(',').filter_map(|text| {
            let text = text.trim();
            let zone = match (text.ends_with('Z'), line.parameter("TZID")) {
                (true, _) => Zone::Utc,
                (false, Some(name)) => Zone::Named(name.to_string()),
                (false, None) => Zone::Here,
            };
            let at = parse_time(text.trim_end_matches('Z'))?;
            Some(self.at(at, text.len() == 8, zone))
        })
    }
}

/// The library wants the end in the zone of the start, so it's looked at here instead.
fn without_until(rule: &str) -> (String, Option<String>) {
    let (until, rest): (Vec<_>, Vec<_>) = rule
        .trim()
        .split(';')
        .partition(|part| part.to_ascii_uppercase().starts_with("UNTIL="));
    let until = until.first().and_then(|until| until.split_once('='));
    (rest.join(";"), until.map(|(_, until)| until.trim().to_string()))
}

/// The times that a rule gives between two others, both included, and whether those are all.
/// They're clock times: a class at nine stays at nine when the clocks change. The library is told
/// they're in UTC, where clocks never do.
fn repeat(
    start: NaiveDateTime,
    rule: &str,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Option<(Vec<NaiveDateTime>, bool)> {
    if !rule.is_ascii() {
        return None;
    }
    let utc = |at: NaiveDateTime| Tz::UTC.from_utc_datetime(&at);
    let rule: RRule<Unvalidated> = rule.parse().ok()?;
    let set = RRuleSet::new(utc(start)).rrule(rule.validate(utc(start)).ok()?);
    let found = set.after(utc(from)).before(utc(to)).all(MOST_OCCURRENCES);
    let times = found.dates.iter().map(|date| date.naive_utc()).collect();
    Some((times, !found.limited))
}

/// An event, before knowing on which days it is.
struct Planned {
    id: String,
    title: String,
    location: String,
    description: String,
    start: When,
    length: TimeDelta,
    is_cancelled: bool,
    is_free: bool,
}

/// Outlook's own field says more than the standard one, which calls "working elsewhere" busy.
fn is_free(event: &Component) -> bool {
    match event.line("X-MICROSOFT-CDO-BUSYSTATUS") {
        Some(line) => matches!(
            line.value.trim().to_ascii_uppercase().as_str(),
            "FREE" | "WORKINGELSEWHERE"
        ),
        None => event.text("TRANSP").trim().eq_ignore_ascii_case("TRANSPARENT"),
    }
}

impl Planned {
    fn read(event: &Component, zones: &Zones) -> Option<Self> {
        let start = zones.when(event.line("DTSTART")?)?;
        let length = match (event.line("DTEND"), event.line("DURATION")) {
            (Some(end), _) => {
                let end = zones.when(end)?;
                match start.all_day {
                    true => end.at - start.at,
                    false => end.instant - start.instant,
                }
            }
            (None, Some(duration)) => length(duration.value.trim())?,
            (None, None) if start.all_day => TimeDelta::days(1),
            (None, None) => TimeDelta::zero(),
        };
        let uid = event.text("UID");
        if uid.is_empty() || length < TimeDelta::zero() {
            return None;
        }
        let title = one_line(&event.text("SUMMARY"));
        let description = event.text("DESCRIPTION");
        Some(Self {
            id: format!("event:{uid}"),
            title: if title.is_empty() { "(no title)".into() } else { title },
            location: one_line(&event.text("LOCATION")),
            description: description.trim().chars().take(LONGEST_DESCRIPTION).collect(),
            start,
            length,
            is_cancelled: event.text("STATUS").eq_ignore_ascii_case("CANCELLED"),
            is_free: is_free(event),
        })
    }

    /// When it starts each time, and whether those are all there are in the window. `None` if the
    /// rule makes no sense.
    fn occurrences(&self, rule: &str, zones: &Zones, window: &Range<DateTime<Utc>>) -> Option<(Vec<When>, bool)> {
        let (rule, until) = without_until(rule);
        let until = match until {
            Some(until) => {
                let at = parse_time(until.trim_end_matches('Z'))?;
                // As a date, it includes that day.
                let at = if until.len() == 8 {
                    at + TimeDelta::days(1) - TimeDelta::seconds(1)
                } else {
                    at
                };
                let zone = if until.ends_with('Z') {
                    Zone::Utc
                } else {
                    self.start.zone.clone()
                };
                Some((at, zones.instant(at, &zone)))
            }
            None => None,
        };
        // A day more on each side, as these are clock times. `on` leaves out what's too much.
        let day = TimeDelta::days(1);
        let from = (window.start - self.length - day).naive_utc();
        let to = (window.end + day).naive_utc();
        let (times, all) = repeat(self.start.at, &rule, from.max(self.start.at), to)?;
        let starts = times
            .into_iter()
            .map(|at| zones.at(at, self.start.all_day, self.start.zone.clone()))
            .filter(|start| match (&until, start.all_day) {
                (None, _) => true,
                (Some((at, _)), true) => start.at <= *at,
                (Some((_, instant)), false) => start.instant <= *instant,
            });
        Some((starts.collect(), all))
    }

    /// The one that starts then, if it's in the window.
    fn on(&self, start: &When, window: &Range<DateTime<Utc>>) -> Option<EventItem> {
        let ends = start.instant + self.length;
        let is_near = start.instant < window.end && (ends > window.start || start.instant >= window.start);
        if self.is_cancelled || !is_near {
            return None;
        }
        let (starts, ends) = match start.all_day {
            true => (
                start.at.date().to_string(),
                (start.at + self.length.max(TimeDelta::days(1))).date().to_string(),
            ),
            false => (start.instant.to_rfc3339(), ends.to_rfc3339()),
        };
        Some(EventItem {
            external_id: self.id.clone(),
            title: self.title.clone(),
            start: starts,
            end: ends,
            all_day: start.all_day,
            location: Some(self.location.clone()),
            description: Some(self.description.clone()),
            // The file has none.
            link: None,
            free: self.is_free,
            calendar: None,
        })
    }
}

/// `P1DT2H30M`, `PT45M`, `P2W`
fn length(text: &str) -> Option<TimeDelta> {
    let mut total = TimeDelta::zero();
    let mut number = String::new();
    let mut is_time = false;
    for c in text.trim_start_matches('+').strip_prefix('P')?.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        if c == 'T' {
            is_time = true;
            continue;
        }
        let count: i64 = std::mem::take(&mut number).parse::<u32>().ok()?.into();
        total += match (c, is_time) {
            ('W', false) => TimeDelta::try_weeks(count)?,
            ('D', false) => TimeDelta::try_days(count)?,
            ('H', true) => TimeDelta::try_hours(count)?,
            ('M', true) => TimeDelta::try_minutes(count)?,
            ('S', true) => TimeDelta::try_seconds(count)?,
            _ => return None,
        };
    }
    number.is_empty().then_some(total)
}
