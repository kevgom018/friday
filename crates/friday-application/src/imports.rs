//! Copying an account's items into Friday's own records: assignments become tasks, and calendars
//! events. Friday answers "what's due?" from her records, so she can do it offline and without asking each
//! service every time.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result, anyhow};
use chrono::{Days, NaiveDate, TimeDelta};
use friday_domain::Timestamp;
use friday_domain::events::DomainEvent;
use friday_domain::integrations::{Account, Integration};
use friday_domain::planning::PlanRepository;
use friday_domain::schedule::{EventImport, EventRepository, ImportedEvent, TimeSpan, reconcile_events};
use friday_domain::work::{ImportWindow, TaskRepository, reconcile_tasks};

use crate::ports::{AccountItems, Clock, EventPublisher, MissingEvent, Whereabouts};
use crate::time::{start_of, to_due};

/// New items are copied from this many days ago...
const DAYS_BACK: u64 = 30;
/// ...to this many days ahead.
const DAYS_AHEAD: u64 = 180;
/// How long an account's "you can't read that one" counts, before Friday asks again.
const HELD_BACK_FOR: TimeDelta = TimeDelta::hours(6);

/// What disconnecting an account would delete.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Copied {
    pub events: usize,
    /// Those that the user wrote notes on.
    pub with_notes: usize,
}

pub struct ImportService {
    tasks: Arc<dyn TaskRepository>,
    calendar: Arc<dyn EventRepository>,
    plans: Arc<dyn PlanRepository>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
    /// The events that an account doesn't let Friday read, and when it said so. Asking about each of
    /// them every time would use up what she may ask in a day.
    held_back: Mutex<HashMap<(Account, String), Timestamp>>,
}

impl ImportService {
    pub fn new(
        tasks: Arc<dyn TaskRepository>,
        calendar: Arc<dyn EventRepository>,
        plans: Arc<dyn PlanRepository>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            tasks,
            calendar,
            plans,
            events,
            clock,
            held_back: Mutex::default(),
        }
    }

    /// Asks the account what it has now and brings the records up to date, `integration` too: it
    /// says which calendars there are, and which ones the user wants. If the account can't
    /// answer, nothing changes.
    pub async fn import(&self, integration: &mut Integration, items: &dyn AccountItems) -> Result<()> {
        let account = Account::of(&integration.name).context("only accounts have something to copy")?;
        let now = self.clock.now();
        let window = window(to_due(now.instant()).day())?;
        let mut chosen = integration.chosen_calendars();
        let mut found = items.fetch(window, chosen.as_deref()).await?;
        if let (Some(ids), Some(listed)) = (&chosen, &found.calendars)
            && !ids.is_empty()
            && !listed.iter().any(|calendar| ids.contains(&calendar.id))
        {
            // Another account, by the look of it: what the user chose in the last one says nothing,
            // nor does what that one held back.
            chosen = None;
            self.ask_again(account);
            found = items.fetch(window, None).await?;
        }
        let source = account.as_str();
        let tasks = self
            .tasks
            .import(source, &mut |here| {
                reconcile_tasks(source, here, &found.tasks, window, now)
            })
            .await?;
        if tasks > 0 {
            self.events.publish(DomainEvent::TasksChanged);
        }
        if !found.events.events.is_empty() {
            // What Friday planned is hers already, in the plan. As events too, blocks would be in
            // their own way.
            let plan = self.plans.load().await?;
            let description = |event: &ImportedEvent| event.description.clone().unwrap_or_default();
            let is_own = |event: &ImportedEvent| plan.is_own_copy(event.id_there(), &description(event));
            found.events.events.retain(|event| !is_own(event));
        }
        let days = days(window)?;
        if let Some(listed) = &found.calendars {
            let here = self.calendar.imported(source).await?;
            if chosen.is_none() {
                integration.disregard_calendars();
            }
            integration.see_calendars(listed, &found.events.calendars_in_use(&here));
            let wanted: Vec<_> = integration.chosen_calendars().unwrap_or_default();
            let is_wanted = |event: &ImportedEvent| event.calendar.as_ref().is_none_or(|id| wanted.contains(id));
            found.events.events.retain(is_wanted);
            found.events.calendars = Some(wanted.iter().cloned().collect());
            let missing: Vec<_> = found.events.missing(&here, days);
            let missing = missing.into_iter().filter_map(|event| {
                Some(MissingEvent {
                    external_id: event.origin.external_id.clone()?,
                    calendar: event.details.calendar.clone(),
                })
            });
            let held_back = self
                .look_for(account, missing.collect(), &wanted, items, &mut found.events)
                .await?;
            integration.hold_back(held_back);
        }
        let events = self
            .calendar
            .import(source, now, &mut |here| {
                reconcile_events(source, here, &found.events, days)
            })
            .await?;
        if events > 0 {
            self.events.publish(DomainEvent::EventsImported);
        }
        tracing::info!("{account}: {tasks} tasks and {events} events are new or different");
        Ok(())
    }

    /// Asks about what's missing before it counts as gone, and puts the answers in `found`. Returns
    /// how many of them the account has and doesn't let Friday read.
    async fn look_for(
        &self,
        account: Account,
        missing: Vec<MissingEvent>,
        calendars: &[String],
        items: &dyn AccountItems,
        found: &mut EventImport,
    ) -> Result<usize> {
        let now = self.clock.now();
        let known: HashSet<String> = {
            let mut all = self.held_back.lock().unwrap_or_else(PoisonError::into_inner);
            all.retain(|_, said| now.instant() - said.instant() < HELD_BACK_FOR);
            let ids = missing.iter().map(|event| &event.external_id);
            ids.filter(|id| all.contains_key(&(account, (*id).clone())))
                .cloned()
                .collect()
        };
        let mut held_back = known.len();
        let ask: Vec<_> = missing
            .into_iter()
            .filter(|event| !known.contains(&event.external_id))
            .collect();
        found.kept.extend(known);
        if ask.is_empty() {
            return Ok(held_back);
        }
        let answers = items.look_for(&ask, calendars).await?;
        // One without an answer isn't known to be gone.
        let answers = answers.into_iter().chain(std::iter::repeat(Whereabouts::Unknown));
        for (event, answer) in ask.into_iter().zip(answers) {
            match answer {
                Whereabouts::Gone => {}
                Whereabouts::There(event) => found.events.push(*event),
                Whereabouts::Unknown => {
                    found.kept.insert(event.external_id);
                }
                Whereabouts::HeldBack => {
                    held_back += 1;
                    let mut all = self.held_back.lock().unwrap_or_else(PoisonError::into_inner);
                    all.insert((account, event.external_id.clone()), now);
                    found.kept.insert(event.external_id);
                }
            }
        }
        Ok(held_back)
    }

    /// Forgets which events an account held back.
    fn ask_again(&self, account: Account) {
        let mut held_back = self.held_back.lock().unwrap_or_else(PoisonError::into_inner);
        held_back.retain(|(of, _), _| *of != account);
    }

    /// What was copied from an account and is still there.
    pub async fn copied(&self, account: Account) -> Result<Copied> {
        let here = self.calendar.imported(account.as_str()).await?;
        Ok(Copied {
            events: here.len(),
            with_notes: here.iter().filter(|event| event.notes.is_some()).count(),
        })
    }

    /// Deletes the events that were copied from an account.
    pub async fn forget(&self, account: Account) -> Result<()> {
        self.ask_again(account);
        if self.calendar.forget(account.as_str()).await? > 0 {
            self.events.publish(DomainEvent::EventsImported);
        }
        Ok(())
    }
}

/// The days that are copied.
pub fn window(today: NaiveDate) -> Result<ImportWindow> {
    let ends = today
        .checked_sub_days(Days::new(DAYS_BACK))
        .zip(today.checked_add_days(Days::new(DAYS_AHEAD)));
    let (from, to) = ends.ok_or_else(|| anyhow!("this computer's date makes no sense"))?;
    Ok(ImportWindow { from, to })
}

/// From the start of the first day to the end of the last.
pub fn days(window: ImportWindow) -> Result<TimeSpan> {
    let after = window.to.checked_add_days(Days::new(1)).unwrap_or(window.to);
    TimeSpan::new(start_of(window.from), start_of(after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_around_today() {
        let window = window(NaiveDate::from_ymd_opt(2027, 1, 31).unwrap()).unwrap();
        assert_eq!(window.from.to_string(), "2027-01-01");
        assert_eq!(window.to.to_string(), "2027-07-30");
    }
}
