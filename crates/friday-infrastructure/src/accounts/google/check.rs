//! `fridayd check-google`: what Friday would get from Google now, next to what she has. For looking at
//! before an update changes anything (docs/operations.md, "Check Google first"). It only reads, it
//! doesn't even bring the database up to date, and it only tells numbers.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, Utc};
use friday_application::imports::{days, window};
use friday_domain::Timestamp;
use friday_domain::integrations::Account;
use friday_domain::planning::copied_block;
use rusqlite::{Connection, OpenFlags};
use serde_json::json;

use super::GoogleReader;
use crate::accounts::serve::{FIND_MAIL, IMPORT, LOOK_FOR, READ_MAIL, Reader};
use crate::accounts::{Accounts, FoundMailItem, Items, MailSearch, MissingItem, WhereaboutsItem};

/// The Google events that are here, by id, with when they start.
fn here(database: &Path, from: DateTime<Utc>, to: DateTime<Utc>) -> Result<HashMap<String, DateTime<Utc>>> {
    let db = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("could not open {}", database.display()))?;
    db.busy_timeout(std::time::Duration::from_secs(5))?;
    // Only columns that every version since the first import has.
    let mut statement = db.prepare(
        "SELECT external_id, starts_at FROM events
         WHERE source = 'google' AND external_id IS NOT NULL AND NOT gone AND starts_at < ?2 AND ends_at > ?1",
    )?;
    let text = |at: DateTime<Utc>| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let rows = statement.query_map([text(from), text(to)], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    rows.map(|row| {
        let (id, start) = row?;
        Ok((id, Timestamp::parse(&start)?.instant()))
    })
    .collect()
}

/// How reading mail goes, without a word of any.
async fn mail(reader: &GoogleReader) -> Result<Vec<String>> {
    let latest = MailSearch {
        most: 10,
        ..Default::default()
    };
    let found = reader.call(FIND_MAIL, &serde_json::to_value(latest)?).await?;
    let found: FoundMailItem = serde_json::from_value(found)?;
    let held_back = found.held_back.map_or(0, |held_back| held_back.at_least);
    let mut lines = vec![
        "Gmail".to_string(),
        format!("  of your 10 latest emails, Friday finds: {}", found.mail.len()),
        format!("    Google says that it left out: {held_back}"),
    ];
    if let Some(email) = found.mail.first() {
        let read = reader.call(READ_MAIL, &json!({ "id": email.id })).await;
        lines.push(match read {
            Ok(_) => "  reading one whole: works".into(),
            Err(err) => format!("  reading one whole: {err:#}"),
        });
    }
    Ok(lines)
}

pub async fn check(accounts: &Accounts, database: &Path) -> Result<String> {
    let credential = accounts.credential(Account::Google).await?;
    let reader = GoogleReader::new(credential.value)?;
    let window = window(Local::now().date_naive())?;
    let span = days(window)?;
    let here = here(database, span.start(), span.end())?;
    let asked = json!({ "from": window.from.to_string(), "to": window.to.to_string() });
    let answer: Items = serde_json::from_value(reader.call(IMPORT, &asked).await?)?;
    let complete = answer.events_complete;
    let calendars = answer.calendars.clone().unwrap_or_default();

    let mut found = HashMap::new();
    let mut in_use: HashSet<String> = HashSet::new();
    in_use.extend(calendars.iter().filter(|one| one.main).map(|one| one.id.clone()));
    let (mut same, mut moved, mut repeating) = (0, 0, 0);
    for event in answer.found()?.events.events {
        let is_own = event
            .description
            .as_deref()
            .is_some_and(|text| copied_block(text).is_some());
        if is_own || found.contains_key(&event.external_id) {
            continue;
        }
        let calendar = event.calendar.unwrap_or_default();
        if let Some(start) = here.get(&event.external_id) {
            in_use.insert(calendar.clone());
            match *start == event.span.start() {
                true => same += 1,
                false => moved += 1,
            }
            repeating += usize::from(event.external_id.contains('_'));
        }
        found.insert(event.external_id, calendar);
    }
    let new = found
        .iter()
        .filter(|(id, calendar)| !here.contains_key(*id) && in_use.contains(*calendar));
    let new = new.count();

    let missing = here.keys().filter(|id| !found.contains_key(*id));
    let missing: Vec<_> = missing
        .map(|id| MissingItem {
            external_id: id.clone(),
            calendar: None,
        })
        .collect();
    let ask = json!({ "events": missing, "calendars": in_use });
    let answers: Vec<WhereaboutsItem> = serde_json::from_value(reader.call(LOOK_FOR, &ask).await?)?;
    let count = |is: fn(&WhereaboutsItem) -> bool| answers.iter().filter(|one| is(one)).count();
    let busy_only = calendars.iter().filter(|one| one.busy_only == Some(true)).count();
    let mut lines = vec![
        "Google Calendar, next to what Friday has now. Nothing was changed.".to_string(),
        format!("  calendars in your list: {}", calendars.len()),
        format!("    Friday would go on reading: {}", in_use.len()),
        format!("    only show when somebody is busy: {busy_only}"),
        format!("  events here now: {}", here.len()),
        format!("    the same in Google: {same}"),
        format!("    in Google at another time: {moved}"),
        format!("    (of those two, dates of repeating events: {repeating})"),
        format!("    not in Google's list: {}", missing.len()),
        format!(
            "      gone there: {}",
            count(|one| matches!(one, WhereaboutsItem::Gone))
        ),
        format!(
            "      there, outside these days: {}",
            count(|one| matches!(one, WhereaboutsItem::There(_)))
        ),
        format!(
            "      held back from Friday: {}",
            count(|one| matches!(one, WhereaboutsItem::HeldBack))
        ),
        format!(
            "      not known: {}",
            count(|one| matches!(one, WhereaboutsItem::Unknown))
        ),
        format!("  events in Google that aren't here yet: {new}"),
    ];
    if !complete {
        lines.push("  Google's answer wasn't complete, so the numbers are too low.".into());
    }
    // One can work without the other.
    lines.extend(match mail(&reader).await {
        Ok(lines) => lines,
        Err(err) => vec![format!("Gmail: {err:#}")],
    });
    Ok(lines.join("\n"))
}
