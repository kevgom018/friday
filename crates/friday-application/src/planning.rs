//! Use cases for the plan: Friday proposes when to work on what, and the user edits, approves or
//! declines it. Whoever asks, a proposal changes nothing until the user approves it.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Local, TimeDelta, Utc};
use friday_domain::audit::{AuditLog, AuditOutcome, ToolRecord};
use friday_domain::events::DomainEvent;
use friday_domain::planning::{
    Block, BlockChange, BlockEdit, BlockId, Clash, Draft, Limits, Plan, PlanRepository, Preferences, Proposal,
    ProposalEdit, ProposalId, Situation, Todo, after,
};
use friday_domain::schedule::{Availability, CalendarEvent, EventRepository, Routine, RoutineRepository, TimeSpan};
use friday_domain::settings::SettingsRepository;
use friday_domain::work::{GoalRepository, GoalStatus, Origin, Task, TaskId, TaskRepository};
use serde_json::{Value, json};

use crate::ports::{Clock, EventPublisher};
use crate::time::{local_midnight, parse_local_datetime, to_local};

/// Blocks from this many days ago are shown, so that the user can say what became of them.
const DAYS_BACK: i64 = 7;
/// How many other times to offer when one is taken.
const ALTERNATIVES: usize = 3;

pub struct PlanService {
    goals: Arc<dyn GoalRepository>,
    tasks: Arc<dyn TaskRepository>,
    calendar: Arc<dyn EventRepository>,
    routines: Arc<dyn RoutineRepository>,
    settings: Arc<dyn SettingsRepository>,
    plans: Arc<dyn PlanRepository>,
    audit: Arc<dyn AuditLog>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
}

/// What [`PlanService`] works with.
pub struct Records {
    pub goals: Arc<dyn GoalRepository>,
    pub tasks: Arc<dyn TaskRepository>,
    pub calendar: Arc<dyn EventRepository>,
    pub routines: Arc<dyn RoutineRepository>,
    pub settings: Arc<dyn SettingsRepository>,
    pub plans: Arc<dyn PlanRepository>,
    pub audit: Arc<dyn AuditLog>,
}

/// The plan as the user sees it.
pub struct PlanView {
    /// In order of time.
    pub blocks: Vec<Block>,
    pub proposal: Option<Proposal>,
    /// There's an approved plan to take back.
    pub can_undo: bool,
    /// Every task that the plan mentions.
    pub tasks: HashMap<TaskId, TaskName>,
    /// Open tasks that can't be planned because nobody said how long they take.
    pub without_estimate: usize,
}

pub struct TaskName {
    pub title: String,
    pub origin: Origin,
}

/// Something is there already. Nothing was changed, and the user can pick what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// What's there.
    pub with: Vec<String>,
    /// Other times that are free, the closest first.
    pub free: Vec<TimeSpan>,
    /// Whose private content `with` is from.
    pub origins: Vec<Origin>,
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "that time is taken by {}", self.with.join(" and "))?;
        let free: Vec<_> = self.free.iter().map(|span| to_local(span.start())).collect();
        match free.is_empty() {
            true => write!(f, "; no other time was found"),
            false => write!(f, "; free instead: {}", free.join(", ")),
        }
    }
}

impl std::error::Error for Conflict {}

/// Another time, or another length, or both.
#[derive(Debug, Clone, Default)]
pub struct NewTime {
    /// Local.
    pub start: Option<String>,
    pub minutes: Option<u32>,
}

impl NewTime {
    fn span(&self, now: TimeSpan) -> Result<TimeSpan> {
        let start = match &self.start {
            Some(start) => parse_local_datetime(start)?,
            None => now.start(),
        };
        let length = match self.minutes {
            Some(0) => bail!("a block needs at least a minute"),
            Some(minutes) if minutes > 24 * 60 => bail!("a block can't be longer than a day"),
            Some(minutes) => TimeDelta::minutes(minutes.into()),
            None => now.length(),
        };
        TimeSpan::new(start, start + length)
    }
}

/// What a plan depends on, as it is now.
struct Facts {
    now: DateTime<Utc>,
    preferences: Preferences,
    events: Vec<CalendarEvent>,
    routines: Vec<Routine>,
    todo: Vec<Todo>,
    tasks: Vec<Task>,
}

impl Facts {
    fn situation<'a>(&'a self, blocks: &'a [Block]) -> Situation<'a> {
        Situation {
            now: self.now,
            preferences: &self.preferences,
            events: &self.events,
            routines: &self.routines,
            todo: &self.todo,
            blocks,
        }
    }

    /// Fails unless nothing else is at that time.
    fn check(&self, blocks: &[Block], block: Option<BlockId>, span: TimeSpan) -> Result<()> {
        let situation = self.situation(blocks);
        let clashes = situation.clashes(&Local, block, span);
        if clashes.is_empty() {
            return Ok(());
        }
        let mut origins = Vec::new();
        let with = clashes.iter().map(|clash| match clash {
            Clash::Event(id) => {
                let event = self.events.iter().find(|event| event.id == *id);
                origins.extend(event.map(|event| event.origin.clone()));
                event.map(|event| event.title.to_string())
            }
            Clash::Routine(id) => {
                let routine = self.routines.iter().find(|routine| routine.id == *id);
                routine.map(|routine| routine.title.to_string())
            }
            Clash::Block(id) => {
                let task = self.tasks.iter().find(|task| task.id == *id);
                origins.extend(task.map(|task| task.origin.clone()));
                task.map(|task| format!("the block for {}", task.title))
            }
        });
        let with = with
            .map(|name| name.unwrap_or_else(|| "something else".into()))
            .collect();
        let conflict = Conflict {
            with,
            free: situation.alternatives(&Local, block, span, ALTERNATIVES),
            origins,
        };
        Err(conflict.into())
    }

    /// The same, for a block of this task.
    fn check_block(&self, blocks: &[Block], block: BlockId, task: TaskId, span: TimeSpan) -> Result<()> {
        if span.start() < self.now {
            bail!("that time has already begun");
        }
        if self.situation(blocks).is_late(&Local, task, span) {
            bail!("that's after the task is due");
        }
        self.check(blocks, Some(block), span)
    }

    fn allowing(mut self, limits: Limits) -> Self {
        self.preferences = self.preferences.with(limits);
        self
    }

    fn propose(&self, plan: &mut Plan, limits: Limits, draft: Draft) {
        let ways_out = match draft.short.is_empty() {
            true => Vec::new(),
            false => self.situation(plan.blocks()).ways_out(&Local),
        };
        plan.propose(draft, ways_out, limits, friday_domain::Timestamp::new(self.now));
    }
}

impl PlanService {
    pub fn new(records: Records, events: Arc<dyn EventPublisher>, clock: Arc<dyn Clock>) -> Self {
        Self {
            goals: records.goals,
            tasks: records.tasks,
            calendar: records.calendar,
            routines: records.routines,
            settings: records.settings,
            plans: records.plans,
            audit: records.audit,
            events,
            clock,
        }
    }

    async fn facts(&self) -> Result<Facts> {
        let now = self.clock.now().instant();
        let settings = self.settings.load().await?;
        let waiting: Vec<_> = self
            .goals
            .list(true)
            .await?
            .iter()
            .filter(|goal| goal.status != GoalStatus::Active)
            .map(|goal| goal.id)
            .collect();
        let tasks = self.tasks.list(true).await?;
        let wanted = tasks
            .iter()
            .filter(|task| task.goal.is_none_or(|goal| !waiting.contains(&goal)));
        Ok(Facts {
            now,
            preferences: settings.planner.preferences()?,
            events: self.calendar.list(Situation::window(now), false).await?,
            routines: self.routines.list(false).await?,
            todo: wanted.filter_map(Todo::of).collect(),
            tasks,
        })
    }

    /// Blocks in the `days` (default: all to come) from `from` (default: last week), and what's
    /// proposed.
    pub async fn view(&self, from: Option<&str>, days: Option<u32>) -> Result<PlanView> {
        let from = match from {
            Some(from) => parse_local_datetime(from)?,
            None => local_midnight(self.clock.now().instant()) - TimeDelta::days(DAYS_BACK),
        };
        let to = days.map(|days| from + TimeDelta::days(days.into()));
        let plan = self.plans.load().await?;
        let mut view = self.show(&plan).await?;
        view.blocks
            .retain(|block| block.span.end() > from && to.is_none_or(|to| block.span.start() < to));
        Ok(view)
    }

    async fn show(&self, plan: &Plan) -> Result<PlanView> {
        use friday_domain::planning::BlockStatus::Removed;
        let mut blocks: Vec<_> = plan.blocks().to_vec();
        blocks.retain(|block| block.status != Removed);
        blocks.sort_by_key(|block| block.span.start());
        let tasks = self.tasks.list(true).await?;
        let open = tasks
            .iter()
            .filter(|task| task.status.is_open() && !task.details.gone && !task.details.submitted);
        Ok(PlanView {
            blocks,
            proposal: plan.open().cloned(),
            can_undo: plan.last_approved().is_some(),
            without_estimate: open.filter(|task| task.estimate.is_none()).count(),
            tasks: tasks
                .into_iter()
                .map(|task| {
                    let name = TaskName {
                        title: task.title.to_string(),
                        origin: task.origin.clone(),
                    };
                    (task.id, name)
                })
                .collect(),
        })
    }

    /// Works out a plan and puts it before the user, in place of one they haven't answered.
    pub async fn make(&self, limits: Limits) -> Result<PlanView> {
        let facts = self.facts().await?.allowing(limits);
        let mut detail = String::new();
        let plan = self
            .update(&mut |plan| {
                let draft = facts.situation(plan.blocks()).draft(&Local);
                if draft.changes.is_empty() && draft.short.is_empty() && draft.overdue.is_empty() {
                    match draft.later.first() {
                        Some(later) => bail!("nothing to plan yet: preparing for what's due begins on {}", later.from),
                        None => bail!(
                            "nothing to plan: every open task that has an estimate has its time already. Tasks without \
                             one can't be planned"
                        ),
                    }
                }
                detail = describe(&draft.changes);
                facts.propose(plan, limits, draft);
                Ok(())
            })
            .await?;
        let id = plan.open().map(|open| open.id.to_string());
        self.record("propose_plan", json!({ "plan": id }), &detail).await;
        self.show(&plan).await
    }

    /// Changes the open proposal: one block gets another time, or (`time` missing) is left out.
    pub async fn edit(&self, plan: &str, revision: u32, block: &str, time: Option<&NewTime>) -> Result<PlanView> {
        let (given, facts) = (plan, self.facts().await?);
        let plan = self
            .update(&mut |plan| {
                let id = proposal(plan, given)?;
                let open = plan.seen(id, revision)?.clone();
                let blocks: Vec<_> = open.changes.iter().map(BlockChange::block).collect();
                let block = starting_with("block", block, &blocks)?;
                let change = open.changes.iter().find(|change| change.block() == block);
                let edit = match (time, change.and_then(BlockChange::new_span)) {
                    (Some(time), Some(span)) => {
                        let span = time.span(span)?;
                        let task = change.context("it was there")?.task();
                        facts.check_block(&after(plan.blocks(), &open.changes), block, task, span)?;
                        ProposalEdit::Move(span)
                    }
                    (Some(_), None) => bail!("the plan takes this block out; leave that out to keep it"),
                    (None, _) => ProposalEdit::LeaveOut,
                };
                plan.edit_proposal(id, revision, block, edit)
            })
            .await?;
        self.show(&plan).await
    }

    /// Makes the changes in the proposal that the user saw. If they can't all be made any more,
    /// none are, and there's a new proposal instead.
    pub async fn approve(&self, plan: &str, revision: u32) -> Result<PlanView> {
        let (given, facts, now) = (plan, self.facts().await?, self.clock.now());
        let (mut stale, mut detail) = (false, String::new());
        let plan = self
            .update(&mut |plan| {
                let id = proposal(plan, given)?;
                let open = plan.seen(id, revision)?.clone();
                if !facts.situation(plan.blocks()).holds(&Local, &open) {
                    stale = true;
                    let mut facts = facts.situation(plan.blocks());
                    let preferences = facts.preferences.with(open.limits);
                    facts.preferences = &preferences;
                    let draft = facts.draft(&Local);
                    let ways_out = match draft.short.is_empty() {
                        true => Vec::new(),
                        false => facts.ways_out(&Local),
                    };
                    match draft.changes.is_empty() && draft.short.is_empty() {
                        true => plan.withdraw(now),
                        false => {
                            plan.propose(draft, ways_out, open.limits, now);
                        }
                    }
                    return Ok(());
                }
                plan.approve(id, revision, now)?;
                let needs = facts.situation(plan.blocks()).draft(&Local).needs;
                plan.settle(id, needs);
                detail = describe(&open.changes);
                Ok(())
            })
            .await?;
        if stale {
            bail!(
                "your schedule has changed since this plan was made, so nothing was planned; Friday made a new version: \
                 look at it and approve that one"
            );
        }
        self.record("approve_plan", json!({ "plan": given, "version": revision }), &detail)
            .await;
        self.show(&plan).await
    }

    pub async fn decline(&self, plan: &str, revision: u32) -> Result<PlanView> {
        let (given, now) = (plan, self.clock.now());
        let plan = self
            .update(&mut |plan| {
                let id = proposal(plan, given)?;
                plan.decline(id, revision, now)
            })
            .await?;
        self.record("decline_plan", json!({ "plan": given, "version": revision }), "")
            .await;
        self.show(&plan).await
    }

    /// Takes back the last plan that was approved.
    pub async fn undo(&self) -> Result<PlanView> {
        let (facts, now) = (self.facts().await?, self.clock.now());
        let mut undone = None;
        let plan = self
            .update(&mut |plan| {
                let free = |plan: &Plan, block, span| facts.situation(plan.blocks()).is_free(&Local, block, span);
                let id = plan.undo(now, free)?;
                let needs = facts.situation(plan.blocks()).draft(&Local).needs;
                plan.settle(id, needs);
                undone = Some(id.to_string());
                Ok(())
            })
            .await?;
        self.record("undo_plan", json!({ "plan": undone }), "").await;
        self.show(&plan).await
    }

    /// Says what became of a block.
    pub async fn edit_block(&self, block: &str, edit: BlockEdit) -> Result<PlanView> {
        let (given, now) = (block, self.clock.now());
        let plan = self
            .update(&mut |plan| {
                let id = block_id(plan, given)?;
                plan.edit_block(id, edit, now).map(drop)
            })
            .await?;
        self.show(&plan).await
    }

    /// Gives a block another time, which stays when Friday plans again.
    pub async fn move_block(&self, block: &str, time: &NewTime) -> Result<PlanView> {
        let (given, facts, now) = (block, self.facts().await?, self.clock.now());
        let plan = self
            .update(&mut |plan| {
                let id = block_id(plan, given)?;
                let block = plan.blocks().iter().find(|block| block.id == id);
                let block = *block.context("it was there")?;
                let span = time.span(block.span)?;
                facts.check_block(plan.blocks(), id, block.task, span)?;
                plan.edit_block(id, BlockEdit::Move(span), now).map(drop)
            })
            .await?;
        self.show(&plan).await
    }

    /// Whether something else is at the time of an event that's about to be saved.
    pub async fn check_event(&self, event: &CalendarEvent) -> Result<()> {
        if event.availability() == Availability::Free || event.span.end() <= self.clock.now().instant() {
            return Ok(());
        }
        let mut facts = self.facts().await?;
        facts.events.retain(|other| other.id != event.id);
        // An appointment doesn't have to be in the hours for studying.
        facts.preferences = Preferences::new("08:00-20:00", &Default::default(), [60, 30, 0, 24 * 60], 0)?;
        facts.check(self.plans.load().await?.blocks(), None, event.span)
    }

    async fn update(&self, edit: &mut (dyn FnMut(&mut Plan) -> Result<()> + Send)) -> Result<Plan> {
        let plan = self.plans.update(self.clock.now(), edit).await?;
        self.events.publish(DomainEvent::PlanChanged);
        Ok(plan)
    }

    /// What was proposed and what the user said is in the audit log, without what it's about.
    async fn record(&self, action: &str, input: Value, detail: &str) {
        let detail = (!detail.is_empty()).then_some(detail);
        let record = ToolRecord::new(self.clock.now(), None, action, &input, AuditOutcome::Ok, detail);
        if let Err(err) = self.audit.record(&record).await {
            tracing::error!("could not write to the audit log: {err:#}");
        }
    }
}

/// `5 new blocks, 1 moved, 0 taken out: 2027-01-11T16:00-04:00 (60 min), ...`
fn describe(changes: &[BlockChange]) -> String {
    let count = |kind: fn(&BlockChange) -> bool| changes.iter().filter(|change| kind(change)).count();
    let times: Vec<_> = changes
        .iter()
        .filter_map(BlockChange::new_span)
        .map(|span| format!("{} ({} min)", to_local(span.start()), span.length().num_minutes()))
        .collect();
    format!(
        "{} new blocks, {} moved, {} taken out: {}",
        count(|change| matches!(change, BlockChange::Add { .. })),
        count(|change| matches!(change, BlockChange::Move { .. })),
        count(|change| matches!(change, BlockChange::Remove { .. })),
        times.join(", ")
    )
}

fn proposal(plan: &Plan, given: &str) -> Result<ProposalId> {
    let ids: Vec<_> = plan.proposals().iter().map(|proposal| proposal.id).collect();
    starting_with("plan", given, &ids)
}

fn block_id(plan: &Plan, given: &str) -> Result<BlockId> {
    let ids: Vec<_> = plan.blocks().iter().map(|block| block.id).collect();
    starting_with("block", given, &ids)
}

fn starting_with<T: Copy + fmt::Display>(kind: &str, given: &str, ids: &[T]) -> Result<T> {
    let prefix = crate::prefix(kind, given)?;
    let found: Vec<_> = ids
        .iter()
        .copied()
        .filter(|id| id.to_string().starts_with(&prefix))
        .collect();
    crate::unique(kind, given, &found)
}
