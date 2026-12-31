//! Copying the plan to a calendar of the user's. Off until they turn it on, which is also what
//! lets Friday do it: only blocks that they approved are ever in the plan. What to write is up to
//! the domain (`Plan::writes`); this looks, writes one thing at a time, and keeps track.
//!
//! It also deletes the events that `Plan::leftovers` names. When Google wants the user's word for
//! that, the question waits until they look for it, and only [`CopyService::answer`] passes on what
//! they said. Nothing but a client's message may lead there.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, TimeDelta, Utc};
use friday_domain::ClientSource;
use friday_domain::audit::{AuditLog, AuditOutcome, ToolRecord};
use friday_domain::events::DomainEvent;
use friday_domain::integrations::{Account, IntegrationName};
use friday_domain::planning::{BlockId, Leftover, PlanRepository, QuestionId, Removal, Write, WriteKind};
use friday_domain::schedule::TimeSpan;
use friday_domain::work::TaskRepository;
use serde_json::json;
use tokio::sync::{Mutex, Notify};
use tokio::time::sleep;

use super::CalendarState;
use crate::ports::{Clock, Deletion, EventPublisher, PlanCalendar, Question, Reply};
use crate::time::{to_local, wait_by_the_clock};

/// How often to look for what the user moved or deleted there.
const EVERY: Duration = Duration::from_secs(30 * 60);
/// After a failure, doubling up to `EVERY`.
const RETRY: Duration = Duration::from_secs(2 * 60);
/// Somebody who opens the schedule again and again leads to one visit in this time. Google counts them.
const FRESH: TimeDelta = TimeDelta::minutes(1);
/// Several changes in a row become one visit.
const PAUSE: Duration = Duration::from_millis(300);

/// A leftover, with the title of its task.
pub struct NamedLeftover {
    pub leftover: Leftover,
    pub title: String,
}

/// What came of trying to delete one that the user asked about.
pub enum Cleared {
    Gone,
    /// Google wants the user's word. `question` is what to answer with.
    Asks {
        question: QuestionId,
        asked: Question,
    },
    /// The user said no, or made the event their own. It stays.
    Kept,
    /// Google doesn't let Friday do it. It stays.
    Refused,
}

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
    /// What Google wants to know, by the block that it's about. Only the last one counts, and
    /// they're never saved: Google asks again.
    questions: StdMutex<HashMap<BlockId, (QuestionId, Question)>>,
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
            questions: StdMutex::default(),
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

    /// Whether copying is on, and probably stops when this account is disconnected.
    pub async fn stops_with(&self, name: &str) -> Result<bool> {
        let account = IntegrationName::new(name).ok().and_then(|name| Account::of(&name));
        if !account.is_some_and(Account::has_the_plans_copy) {
            return Ok(false);
        }
        Ok(CalendarState::of(&self.plans.load().await?).is_some())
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
        let state = |plan: &friday_domain::planning::Plan| {
            CalendarState::of(plan).map(|state| CalendarState {
                synced_at: None,
                ..state
            })
        };
        let is_same = before.blocks() == after.blocks()
            && before.in_calendar() == after.in_calendar()
            && state(&before) == state(&after);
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
        if let Some(watch) = plan.watch(now.instant()) {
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
        }
        self.clear(&calendar).await?;
        if plan.is_uncertain(now.instant()) {
            bail!("Google Calendar may not have everything yet; Friday will look again in a few minutes");
        }
        Ok(())
    }

    /// Deletes what hasn't been tried yet. What Google asks about waits for the user.
    async fn clear(&self, calendar: &str) -> Result<()> {
        let plan = self.plans.load().await?;
        let mut asks = false;
        for leftover in plan.leftovers().iter().filter(|one| one.removal.is_none()) {
            // Google keeps each question for days. One is enough to know that it asks.
            if asks {
                self.set_removal(leftover, Some(Removal::Asks)).await?;
                continue;
            }
            let deletion = self.calendar.delete(calendar, leftover, None).await?;
            asks = matches!(deletion, Deletion::Asks(_));
            self.keep_track(leftover, &deletion, None, None).await?;
        }
        Ok(())
    }

    /// Events of blocks that aren't planned any more, which are still in the calendar.
    pub async fn leftovers(&self) -> Result<Vec<NamedLeftover>> {
        let mut named = Vec::new();
        for leftover in self.plans.load().await?.leftovers() {
            let task = self.tasks.find(leftover.block.task).await?;
            let title = task.map(|task| task.title.to_string()).unwrap_or_default();
            named.push(NamedLeftover { leftover, title });
        }
        Ok(named)
    }

    /// The user wants this one gone. Google may ask them first. `by` is the device they said it on, if
    /// it wasn't this computer.
    pub async fn delete_leftover(&self, block: &str, by: Option<&ClientSource>) -> Result<Cleared> {
        self.delete(BlockId::parse(block)?, None, by).await
    }

    /// What the user said to a question of Google's: one of its options, or `None` if they closed
    /// it. This is the only way to answer one, and only for clients.
    pub async fn answer(
        &self,
        block: &str,
        question: &str,
        choice: Option<&str>,
        by: Option<&ClientSource>,
    ) -> Result<Cleared> {
        let (block, question) = (BlockId::parse(block)?, QuestionId::parse(question)?);
        let reply = {
            let mut questions = self.questions.lock().unwrap_or_else(PoisonError::into_inner);
            let (_, asked) = questions
                .get(&block)
                .filter(|(id, _)| *id == question)
                .context("Google isn't waiting for that answer any more; ask to delete the event again")?;
            if let Some(choice) = choice
                && !asked.options.iter().any(|option| option.value == choice)
            {
                bail!("that isn't one of the answers that Google offers");
            }
            let reply = Reply {
                state: asked.state.clone(),
                choice: choice.map(str::to_string),
            };
            questions.remove(&block);
            reply
        };
        self.delete(block, Some(&reply), by).await
    }

    async fn delete(&self, block: BlockId, reply: Option<&Reply>, by: Option<&ClientSource>) -> Result<Cleared> {
        let _one = self.one_at_a_time.lock().await;
        let plan = self.plans.load().await?;
        let calendar = plan.copy().map(|copy| copy.calendar.clone());
        let calendar = calendar.context("the plan isn't copied to Google Calendar")?;
        let leftover = plan.leftovers().into_iter().find(|one| one.block.id == block);
        // Whoever asks may have seen it a while ago.
        let Some(leftover) = leftover else {
            return Ok(Cleared::Gone);
        };
        let deletion = self.calendar.delete(&calendar, &leftover, reply).await?;
        self.keep_track(&leftover, &deletion, reply, by).await?;
        self.events.publish(DomainEvent::PlanChanged);
        Ok(match deletion {
            Deletion::Deleted | Deletion::Gone => Cleared::Gone,
            Deletion::Declined | Deletion::Changed => Cleared::Kept,
            Deletion::Refused => Cleared::Refused,
            Deletion::Asks(asked) => {
                let question = QuestionId::new();
                let mut questions = self.questions.lock().unwrap_or_else(PoisonError::into_inner);
                questions.insert(block, (question, asked.clone()));
                Cleared::Asks { question, asked }
            }
        })
    }

    /// Saves how deleting one went, and puts it in the audit log.
    async fn keep_track(
        &self,
        leftover: &Leftover,
        deletion: &Deletion,
        reply: Option<&Reply>,
        by: Option<&ClientSource>,
    ) -> Result<()> {
        // Closing a question isn't an answer: it can still be asked.
        let is_closed = reply.is_some_and(|reply| reply.choice.is_none());
        let removal = match deletion {
            Deletion::Deleted | Deletion::Gone => None,
            Deletion::Asks(_) => Some(Removal::Asks),
            Deletion::Declined if is_closed => Some(Removal::Asks),
            Deletion::Declined | Deletion::Changed => Some(Removal::Kept),
            Deletion::Refused => Some(Removal::Refused),
        };
        self.set_removal(leftover, removal).await?;
        let when = when(leftover.span);
        let (outcome, detail) = match deletion {
            Deletion::Deleted => {
                let allowed = if reply.is_some() { ", which you allowed" } else { "" };
                (AuditOutcome::Ok, format!("deleted a block's event{allowed}: {when}"))
            }
            Deletion::Declined if !is_closed => (
                AuditOutcome::Declined,
                format!("you kept the event of a block that isn't planned: {when}"),
            ),
            Deletion::Refused => (
                AuditOutcome::Error,
                format!("Google didn't let Friday delete an event: {when}"),
            ),
            _ => return Ok(()),
        };
        self.record_as("delete_from_calendar", outcome, detail, by).await;
        Ok(())
    }

    async fn set_removal(&self, leftover: &Leftover, removal: Option<Removal>) -> Result<()> {
        let update = &mut |plan: &mut friday_domain::planning::Plan| {
            plan.cleared(leftover, removal);
            Ok(())
        };
        self.plans.update(self.clock.now(), update).await?;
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
        self.record_as(action, AuditOutcome::Ok, detail, None).await;
    }

    async fn record_as(&self, action: &str, outcome: AuditOutcome, detail: String, by: Option<&ClientSource>) {
        let detail = (!detail.is_empty()).then_some(detail.as_str());
        let mut record = ToolRecord::new(self.clock.now(), None, action, &json!({}), outcome, detail);
        record.source = by.cloned();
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
    format!("{what}: {}", when(write.block.span))
}

fn when(span: TimeSpan) -> String {
    format!("{} ({} min)", to_local(span.start()), span.length().num_minutes())
}
