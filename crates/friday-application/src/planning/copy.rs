//! Copying the plan to a calendar of the user's. Off until they turn it on, which is also what
//! lets Friday do it: only blocks that they approved are ever in the plan. What to write is up to
//! the domain (`Plan::writes`); this looks, writes one thing at a time, and keeps track.

use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, TimeDelta, Utc};
use friday_domain::audit::{AuditLog, AuditOutcome, ToolRecord};
use friday_domain::events::DomainEvent;
use friday_domain::planning::{PlanRepository, Write, WriteKind};
use friday_domain::work::TaskRepository;
use serde_json::json;
use tokio::sync::{Mutex, Notify};
use tokio::time::sleep;

use super::CalendarState;
use crate::ports::{Clock, EventPublisher, PlanCalendar};
use crate::time::{to_local, wait_by_the_clock};

/// How often to look for what the user moved or deleted there.
const EVERY: Duration = Duration::from_secs(30 * 60);
/// After a failure, doubling up to `EVERY`.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// Somebody who opens the schedule again and again leads to one visit in this time. Google counts them.
const FRESH: TimeDelta = TimeDelta::minutes(1);
/// Several changes in a row become one visit.
const PAUSE: Duration = Duration::from_millis(300);

pub struct CopyService {
    plans: Arc<dyn PlanRepository>,
    tasks: Arc<dyn TaskRepository>,
    calendar: Arc<dyn PlanCalendar>,
    audit: Arc<dyn AuditLog>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
    changed: Arc<Notify>,
    /// Two at once could both write the same block.
    one_at_a_time: Mutex<()>,
    /// When the last visit was, or was asked for.
    looked: StdMutex<Option<DateTime<Utc>>>,
}

impl CopyService {
    /// `changed` says when the plan did.
    pub fn new(
        plans: Arc<dyn PlanRepository>,
        tasks: Arc<dyn TaskRepository>,
        calendar: Arc<dyn PlanCalendar>,
        audit: Arc<dyn AuditLog>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
        changed: Arc<Notify>,
    ) -> Self {
        Self {
            plans,
            tasks,
            calendar,
            audit,
            events,
            clock,
            changed,
            one_at_a_time: Mutex::default(),
            looked: StdMutex::default(),
        }
    }

    /// Turns copying on or off. On again tries again at once. What was written stays in the
    /// calendar when it's turned off.
    pub async fn turn(&self, on: bool) -> Result<()> {
        if on {
            let calendar = self.calendar.find().await?;
            let copy_to = &mut |plan: &mut friday_domain::planning::Plan| {
                plan.copy_to(calendar.clone());
                Ok(())
            };
            self.plans.update(self.clock.now(), copy_to).await?;
            self.record("copy_plan_on", String::new()).await;
            // If it fails, the plan says why.
            let _ = self.sync().await;
            // For `keep_up_to_date`, which was waiting for it to be on.
            self.changed.notify_one();
            return Ok(());
        }
        let _one = self.one_at_a_time.lock().await;
        self.plans
            .update(self.clock.now(), &mut |plan| {
                plan.stop_copying();
                Ok(())
            })
            .await?;
        self.events.publish(DomainEvent::PlanChanged);
        self.record("copy_plan_off", String::new()).await;
        self.calendar.sign_out().await
    }

    /// Runs for as long as Friday does. Does nothing while it's off.
    pub async fn keep_up_to_date(&self) {
        let mut retry = RETRY;
        loop {
            let wait = match self.sync().await {
                Ok(true) => {
                    retry = RETRY;
                    Some(EVERY)
                }
                Ok(false) => None,
                Err(err) => {
                    tracing::warn!("couldn't copy the plan to the calendar: {err:#}");
                    let wait = retry;
                    retry = (retry * 2).min(EVERY);
                    Some(wait)
                }
            };
            match wait {
                Some(wait) => {
                    tokio::select! {
                        _ = wait_by_the_clock(self.clock.as_ref(), wait) => {}
                        _ = self.changed.notified() => sleep(PAUSE).await,
                    }
                }
                None => {
                    self.changed.notified().await;
                    sleep(PAUSE).await;
                }
            }
        }
    }

    /// Somebody is looking at the plan, so what the user changed in their calendar should show
    /// soon. Nobody waits for it: `keep_up_to_date` goes to look, and tells the clients.
    pub fn look_soon(&self) {
        let now = self.clock.now().instant();
        let mut looked = self.looked.lock().unwrap_or_else(PoisonError::into_inner);
        if !looked.is_some_and(|at| (at..at + FRESH).contains(&now)) {
            *looked = Some(now);
            self.changed.notify_one();
        }
    }

    /// The user asked for it now. How it went, unless it's off.
    pub async fn refresh(&self) -> Option<CalendarState> {
        let result = self.sync().await;
        // Also when nothing changed: when it was last looked at did.
        if !matches!(result, Ok(false)) {
            self.events.publish(DomainEvent::PlanChanged);
        }
        let state = match self.plans.load().await {
            Ok(plan) => CalendarState::of(&plan)?,
            Err(_) => CalendarState::default(),
        };
        // The plan says what's wrong, except when it can't be saved or read.
        let problem = state.problem.or_else(|| result.err().map(|err| format!("{err:#}")));
        Some(CalendarState { problem, ..state })
    }

    /// Makes the calendar say what the plan says, after taking over what the user changed there.
    /// Returns whether it's on.
    pub async fn sync(&self) -> Result<bool> {
        let _one = self.one_at_a_time.lock().await;
        *self.looked.lock().unwrap_or_else(PoisonError::into_inner) = Some(self.clock.now().instant());
        let before = self.plans.load().await?;
        if before.copy().is_none() {
            return Ok(false);
        }
        let result = self.bring_up_to_date().await;
        let now = self.clock.now();
        let problem = result.as_ref().err().map(|err| format!("{err:#}"));
        let after = self
            .plans
            .update(now, &mut |plan| {
                plan.copied(problem.clone(), now);
                Ok(())
            })
            .await?;
        let problem = |plan: &friday_domain::planning::Plan| plan.copy().map(|copy| copy.problem.clone());
        let is_same = before.blocks() == after.blocks()
            && before.in_calendar() == after.in_calendar()
            && problem(&before) == problem(&after);
        if !is_same || before.copy().is_some_and(|copy| copy.synced_at.is_none()) {
            self.events.publish(DomainEvent::PlanChanged);
        }
        result.map(|()| true)
    }

    async fn bring_up_to_date(&self) -> Result<()> {
        let now = self.clock.now();
        let mut plan = self.plans.load().await?;
        let Some(calendar) = plan.copy().map(|copy| copy.calendar.clone()) else {
            return Ok(());
        };
        let Some(watch) = plan.watch(now.instant()) else {
            return Ok(());
        };
        let seen = self.calendar.look(&calendar, &watch).await?;
        plan = self
            .plans
            .update(now, &mut |plan| {
                plan.observe(&seen, now);
                Ok(())
            })
            .await?;
        for write in plan.writes(now.instant()) {
            self.write(&calendar, &write).await?;
        }
        if plan.is_uncertain(now.instant()) {
            anyhow::bail!("Google Calendar may not have everything yet; Friday will look again in a few minutes");
        }
        Ok(())
    }

    async fn write(&self, calendar: &str, write: &Write) -> Result<()> {
        let task = self.tasks.find(write.block.task).await?;
        let title = task.context("this block's task is gone")?.title.to_string();
        // Saved first: whatever happens next, Friday knows that she tried.
        let now = self.clock.now();
        let began = self.plans.update(now, &mut |plan| plan.begin(write, now)).await;
        if began.is_err() {
            // The user changed the plan meanwhile, and that starts another round.
            return Ok(());
        }
        let entry = self.calendar.write(calendar, write, &title).await?;
        self.plans
            .update(self.clock.now(), &mut |plan| {
                plan.finish(write, entry.clone());
                Ok(())
            })
            .await?;
        self.record("write_to_calendar", describe(write)).await;
        Ok(())
    }

    /// What was written and when it is, without what it's about.
    async fn record(&self, action: &str, detail: String) {
        let detail = (!detail.is_empty()).then_some(detail.as_str());
        let record = ToolRecord::new(self.clock.now(), None, action, &json!({}), AuditOutcome::Ok, detail);
        if let Err(err) = self.audit.record(&record).await {
            tracing::error!("could not write to the audit log: {err:#}");
        }
    }
}

fn describe(write: &Write) -> String {
    let what = match write.kind {
        WriteKind::Create => "added a block",
        WriteKind::Move(_) => "moved a block",
        WriteKind::Retire(_) => "marked a block as not planned",
        WriteKind::Restore(_) => "marked a block as planned again",
    };
    let span = write.block.span;
    let minutes = span.length().num_minutes();
    format!("{what}: {} ({minutes} min)", to_local(span.start()))
}
