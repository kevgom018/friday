//! Copying an account's items into Friday's own records: assignments become tasks, and calendars
//! events. Friday answers "what's due?" from her records, so she can do it offline and without asking each
//! service every time.

use std::sync::Arc;

use anyhow::{Result, anyhow};
use chrono::{Days, NaiveDate};
use friday_domain::events::DomainEvent;
use friday_domain::integrations::Account;
use friday_domain::planning::PlanRepository;
use friday_domain::schedule::{EventRepository, ImportedEvent, TimeSpan, reconcile_events};
use friday_domain::work::{ImportWindow, TaskRepository, reconcile_tasks};

use crate::ports::{AccountItems, Clock, EventPublisher};
use crate::time::{start_of, to_due};

/// New items are copied from this many days ago...
const DAYS_BACK: u64 = 30;
/// ...to this many days ahead.
const DAYS_AHEAD: u64 = 180;

pub struct ImportService {
    tasks: Arc<dyn TaskRepository>,
    calendar: Arc<dyn EventRepository>,
    plans: Arc<dyn PlanRepository>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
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
        }
    }

    /// Asks the account what it has now and brings the records up to date. If it can't answer
    /// completely, nothing changes.
    pub async fn import(&self, account: Account, items: &dyn AccountItems) -> Result<()> {
        let now = self.clock.now();
        let window = window(to_due(now.instant()).day())?;
        let mut found = items.fetch(window).await?;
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
            let is_own = |event: &ImportedEvent| plan.is_own_copy(&event.external_id, &description(event));
            found.events.events.retain(|event| !is_own(event));
        }
        let days = days(window)?;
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
}

fn window(today: NaiveDate) -> Result<ImportWindow> {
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
