//! Finding emails in Mail. Dates, senders and subjects come from every folder in a few questions, and are looked
//! through here, which is fast. Texts are slow, about a third of a second each the first time. So they're only
//! fetched for the emails that are shown, and to look for words in them, from the newest on and while there's
//! time. Measured in docs/decisions/0046-mail-through-the-mac.md.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use anyhow::Result;
use chrono::{DateTime, TimeDelta, Utc};
use friday_application::time::{parse_local_datetime, start_of};
use friday_domain::mail::{has_words, is_from};
use friday_domain::work::parse_date;
use serde::Deserialize;
use tokio::time::Instant;

use super::super::items::{FoundMailItem, MailItem, MailSearch, one_line};
use super::app::{App, Trouble};
use super::{LONGEST_TEXT, without_sign_ins};

/// How many of a folder's newest emails to look at.
const MOST_IN_A_FOLDER: usize = 1000;
/// How many texts to ask for at once.
const TEXTS_AT_ONCE: usize = 20;
/// Kept for the texts of what was found, when looking for words takes long.
const TO_SHOW_THEM: Duration = Duration::from_secs(12);
/// How much of each email a search shows.
const FIRST_WORDS: usize = 300;

/// What the script says of all folders.
#[derive(Deserialize)]
pub struct Headers {
    folders: Vec<Folder>,
    /// It had no time for the other folders.
    stopped_early: bool,
}

/// One folder, newest first. The lists go together.
#[derive(Deserialize)]
struct Folder {
    name: String,
    place: usize,
    /// How many emails it has. There may be fewer in the lists.
    total: usize,
    ids: Vec<i64>,
    dates: Vec<String>,
    senders: Vec<Option<String>>,
    subjects: Vec<Option<String>>,
    marks: Vec<bool>,
}

#[derive(Deserialize)]
struct Text {
    id: i64,
    text: Option<String>,
    to: Option<String>,
}

/// An email that may be one of those that are looked for.
#[derive(Debug, Clone)]
struct Candidate {
    id: i64,
    folder: String,
    /// Where it is now, which is faster to find than its id.
    folder_place: usize,
    place: usize,
    date: String,
    at: DateTime<Utc>,
    sender: String,
    subject: String,
    unread: bool,
}

/// What fits by everything except the words in the text. Newest first, each once.
struct Candidates {
    all: Vec<Candidate>,
    /// Some that could fit weren't looked at.
    some_missing: bool,
}

fn candidates(headers: Headers, search: &MailSearch) -> Result<Candidates> {
    let since = search.since.as_deref().map(parse_date).transpose()?.map(start_of);
    let until = search.until.as_deref().map(parse_date).transpose()?;
    let until = until.map(|day| start_of(day + TimeDelta::days(1)));
    let mut some_missing = false;
    let mut all = Vec::new();
    for folder in headers.folders {
        let known = folder.ids.len();
        let mut oldest: Option<DateTime<Utc>> = None;
        let lists = folder
            .ids
            .into_iter()
            .zip(folder.dates)
            .zip(folder.senders)
            .zip(folder.subjects)
            .zip(folder.marks);
        for (index, ((((id, date), sender), subject), is_read)) in lists.enumerate() {
            let at = parse_local_datetime(&date)?;
            oldest = Some(oldest.map_or(at, |oldest| oldest.min(at)));
            let sender = one_line(&sender.unwrap_or_default());
            let fits = since.is_none_or(|since| at >= since)
                && until.is_none_or(|until| at < until)
                && !(search.unread && is_read)
                && search.from.as_deref().is_none_or(|from| is_from(from, &sender));
            if fits {
                all.push(Candidate {
                    id,
                    folder: folder.name.clone(),
                    folder_place: folder.place,
                    place: index + 1,
                    date,
                    at,
                    sender,
                    subject: one_line(&subject.unwrap_or_default()),
                    unread: !is_read,
                });
            }
        }
        // Those that weren't asked for are older than all that were.
        let reaches_back = since.is_some_and(|since| oldest.is_some_and(|oldest| oldest < since));
        some_missing |= folder.total > known && !reaches_back;
    }
    all.sort_by_key(|one| std::cmp::Reverse(one.at));
    // An email can be in two folders.
    let mut seen = HashSet::new();
    all.retain(|one| seen.insert(one.id));
    Ok(Candidates { all, some_missing })
}

pub async fn find(app: &App, account: &str, search: &MailSearch, until: Instant) -> Result<FoundMailItem> {
    let args = [account.to_string(), MOST_IN_A_FOLDER.to_string()];
    // Half of the time at most, so that what was found can also be shown.
    let for_headers = Instant::now() + until.saturating_duration_since(Instant::now()) / 2;
    let (headers, just_opened) = app.ask_open::<Headers>("headers", &args, for_headers).await?;
    let has_all_folders = !headers.stopped_early;
    let Candidates { all, some_missing } = candidates(headers, search)?;

    let mut texts: HashMap<i64, Text> = HashMap::new();
    let mut chosen: Vec<Candidate> = Vec::new();
    let mut ran_out_of_time = false;
    // Those with the words in the subject or the sender are found whatever happens next.
    let in_header = |one: &Candidate| has_words(&search.words, &format!("{}\n{}", one.subject, one.sender));
    let sure: HashSet<i64> = all.iter().filter(|one| in_header(one)).map(|one| one.id).collect();
    for (index, one) in all.iter().enumerate() {
        if chosen.len() == search.most {
            break;
        }
        if sure.contains(&one.id) {
            chosen.push(one.clone());
            continue;
        }
        if !texts.contains_key(&one.id) && !ran_out_of_time {
            let next = all[index..].iter().filter(|one| !sure.contains(&one.id));
            let next: Vec<_> = next.take(TEXTS_AT_ONCE).collect();
            ran_out_of_time = !fetch(app, account, &next, &mut texts, until - TO_SHOW_THEM).await?;
        }
        let Some(text) = texts.get(&one.id) else { continue };
        let whole = format!(
            "{}\n{}\n{}",
            one.subject,
            one.sender,
            text.text.as_deref().unwrap_or_default()
        );
        if has_words(&search.words, &whole) {
            chosen.push(one.clone());
        }
    }

    for some in chosen.chunks(TEXTS_AT_ONCE) {
        let without: Vec<_> = some.iter().filter(|one| !texts.contains_key(&one.id)).collect();
        if !without.is_empty() && !fetch(app, account, &without, &mut texts, until).await? {
            break;
        }
    }
    let is_full = chosen.len() == search.most;
    let mail = chosen.into_iter().map(|one| {
        let text = texts.remove(&one.id);
        shown(one, text)
    });
    Ok(FoundMailItem {
        mail: mail.collect::<Result<_>>()?,
        held_back: None,
        stopped_early: !has_all_folders || ran_out_of_time || (some_missing && !is_full),
        just_opened,
    })
}

/// Adds the texts of these. `false` if there was no time for all of them.
async fn fetch(
    app: &App,
    account: &str,
    wanted: &[&Candidate],
    texts: &mut HashMap<i64, Text>,
    until: Instant,
) -> Result<bool> {
    if until <= Instant::now() + Duration::from_secs(1) {
        return Ok(false);
    }
    let mut args = vec![account.to_string(), LONGEST_TEXT.to_string()];
    for one in wanted {
        args.extend([one.folder_place.to_string(), one.place.to_string(), one.id.to_string()]);
    }
    let found = match app.ask_open::<Vec<Text>>("texts", &args, until).await {
        Ok((found, _)) => found,
        // What the headers say is still worth showing.
        Err(err) if matches!(err.downcast_ref(), Some(Trouble::Slow(_))) => return Ok(false),
        Err(err) => return Err(err),
    };
    texts.extend(found.into_iter().map(|text| (text.id, text)));
    // One that isn't there and wasn't for lack of time has gone meanwhile.
    Ok(wanted.iter().all(|one| texts.contains_key(&one.id)) || Instant::now() < until - Duration::from_secs(1))
}

fn shown(one: Candidate, text: Option<Text>) -> Result<MailItem> {
    let (text, to) = text.map(|text| (text.text, text.to)).unwrap_or_default();
    let mut item = without_sign_ins(MailItem {
        id: format!("{}:{}", one.id, one.folder),
        from: one.sender,
        to: to.unwrap_or_default(),
        subject: one.subject,
        at: one.date,
        unread: one.unread,
        text: text.unwrap_or_default(),
        link: None,
    })?;
    // Cut after hiding, which needs all of it.
    item.text = one_line(&item.text).chars().take(FIRST_WORDS).collect();
    Ok(item)
}
