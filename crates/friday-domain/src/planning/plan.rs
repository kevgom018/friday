//! The plan: the user's work blocks, and what Friday proposes to change about them. Nothing a
//! proposal says happens before the user approves it, and only the version they saw can be
//! approved.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Utc};

use super::copy::CalendarCopy;
use super::draft::Draft;
use super::review::Review;
use super::scheduler::Shortage;
use super::suggest::Suggestion;
use crate::schedule::TimeSpan;
use crate::shared::{Timestamp, Title, named_enum, typed_id};
use crate::work::{Edit, TaskId};

typed_id!(BlockId);
typed_id!(ProposalId);

named_enum!(BlockStatus {
    Planned = "planned",
    Done = "done",
    /// Its time passed, and nobody said it was done.
    Missed = "missed",
    /// Not then. Its work still has to be done some time.
    Skipped = "skipped",
    /// Its work isn't needed after all.
    Dropped = "dropped",
    /// Taken out by a plan that the user approved, or with one that they undid.
    Removed = "removed",
});

/// Time set aside for a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub id: BlockId,
    pub task: TaskId,
    pub span: TimeSpan,
    pub status: BlockStatus,
    /// The user chose this time, so planning leaves it alone.
    pub pinned: bool,
}

impl Block {
    /// Still to come, or going on now.
    pub fn is_ahead(&self, now: DateTime<Utc>) -> bool {
        self.status == BlockStatus::Planned && self.span.end() > now
    }

    fn has_begun(&self, now: DateTime<Utc>) -> bool {
        self.span.start() <= now
    }
}

/// What the user can say about a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockEdit {
    Done,
    Skip,
    Drop,
    /// Back to planned.
    Restore,
    Move(TimeSpan),
}

/// One thing that a proposal changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockChange {
    Add {
        block: BlockId,
        task: TaskId,
        span: TimeSpan,
        /// The user picked this time while looking at the proposal.
        pinned: bool,
    },
    Move {
        block: BlockId,
        task: TaskId,
        from: TimeSpan,
        to: TimeSpan,
        pinned: bool,
    },
    Remove {
        block: BlockId,
        task: TaskId,
        span: TimeSpan,
    },
}

impl BlockChange {
    pub fn block(&self) -> BlockId {
        match self {
            Self::Add { block, .. } | Self::Move { block, .. } | Self::Remove { block, .. } => *block,
        }
    }

    pub fn task(&self) -> TaskId {
        match self {
            Self::Add { task, .. } | Self::Move { task, .. } | Self::Remove { task, .. } => *task,
        }
    }

    /// When the block will be.
    pub fn new_span(&self) -> Option<TimeSpan> {
        match self {
            Self::Add { span, .. } => Some(*span),
            Self::Move { to, .. } => Some(*to),
            Self::Remove { .. } => None,
        }
    }

    /// When it is now.
    pub fn old_span(&self) -> Option<TimeSpan> {
        match self {
            Self::Add { .. } => None,
            Self::Move { from, .. } => Some(*from),
            Self::Remove { span, .. } => Some(*span),
        }
    }
}

named_enum!(ProposalStatus {
    Open = "open",
    Approved = "approved",
    Declined = "declined",
    /// A newer one took its place.
    Replaced = "replaced",
    /// It was approved, and then undone.
    Undone = "undone",
});

/// What the user allowed for one plan only, in place of their usual preferences.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    pub daily_minutes: Option<u32>,
    pub buffer_hours: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub id: ProposalId,
    /// Goes up with every edit.
    pub revision: u32,
    pub status: ProposalStatus,
    pub limits: Limits,
    /// Tasks and estimates that aren't on the board until the user approves this.
    pub suggestions: Vec<Suggestion>,
    /// In order of time.
    pub changes: Vec<BlockChange>,
    /// What there's no time for before its deadline...
    pub short: Vec<Shortage>,
    /// ...and what would make everything fit. The user decides.
    pub ways_out: Vec<Limits>,
    /// Too far away to plan yet.
    pub later: Vec<Later>,
    /// Its deadline has passed.
    pub overdue: Vec<TaskId>,
    /// What this proposal answers, or once it's decided, what it left open. See [`Plan::is_news`].
    pub needs: BTreeSet<String>,
    pub created_at: Timestamp,
    pub decided_at: Option<Timestamp>,
}

/// Work that will be planned from `from` on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Later {
    pub task: TaskId,
    pub from: chrono::NaiveDate,
}

/// What the user can change in a proposal before approving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposalEdit {
    /// Another time for a block.
    Move(TimeSpan),
    /// Approve the rest without this change.
    LeaveOut,
}

/// What an answer means for the tasks on the board. Saved together with the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskChange {
    /// Add the task, or give it the estimate.
    Accept(Suggestion),
    /// Take that back, unless the user has changed it since.
    TakeBack(Suggestion),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub(super) blocks: Vec<Block>,
    /// Oldest first. At most one is open.
    proposals: Vec<Proposal>,
    pub(super) copy: Option<CalendarCopy>,
    pub(super) review: Review,
    /// Since loading, for the repository to save.
    tasks: Vec<TaskChange>,
}

impl Plan {
    /// Rebuilds a saved plan. Only repositories should call this.
    pub fn restore(blocks: Vec<Block>, proposals: Vec<Proposal>, copy: Option<CalendarCopy>, review: Review) -> Self {
        Self {
            blocks,
            proposals,
            copy,
            review,
            tasks: Vec::new(),
        }
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn proposals(&self) -> &[Proposal] {
        &self.proposals
    }

    pub fn task_changes(&self) -> &[TaskChange] {
        &self.tasks
    }

    /// What's waiting for the user's answer.
    pub fn open(&self) -> Option<&Proposal> {
        self.proposals
            .iter()
            .find(|proposal| proposal.status == ProposalStatus::Open)
    }

    /// What `undo` would take back.
    pub fn last_approved(&self) -> Option<&Proposal> {
        let mut approved = self.proposals.iter().rev();
        approved.find(|proposal| proposal.status == ProposalStatus::Approved)
    }

    /// Whether `needs` has anything that the user hasn't seen and answered yet. Without this, a
    /// plan that was declined would come back every night.
    pub fn is_news(&self, needs: &BTreeSet<String>) -> bool {
        let answered = self
            .proposals
            .iter()
            .filter(|proposal| proposal.decided_at.is_some() && proposal.status != ProposalStatus::Replaced)
            .max_by_key(|proposal| proposal.decided_at);
        let open = self.open();
        let known = |need| [answered, open].iter().flatten().any(|seen| seen.needs.contains(need));
        !needs.iter().all(known)
    }

    /// Puts a draft before the user, in place of the one that's open.
    pub fn propose(&mut self, draft: Draft, ways_out: Vec<Limits>, limits: Limits, now: Timestamp) -> ProposalId {
        self.withdraw(now);
        let id = ProposalId::new();
        self.proposals.push(Proposal {
            id,
            revision: 1,
            status: ProposalStatus::Open,
            limits,
            suggestions: draft.suggestions,
            changes: draft.changes,
            short: draft.short,
            ways_out,
            later: draft.later,
            overdue: draft.overdue,
            needs: draft.needs,
            created_at: now,
            decided_at: None,
        });
        id
    }

    /// Takes the open proposal back, because the schedule isn't what it was.
    pub fn withdraw(&mut self, now: Timestamp) {
        for open in self.proposals.iter_mut().filter(|it| it.status == ProposalStatus::Open) {
            open.status = ProposalStatus::Replaced;
            open.decided_at = Some(now);
        }
    }

    /// The open proposal, if it's still the version that the user is looking at.
    pub fn seen(&self, id: ProposalId, revision: u32) -> Result<&Proposal> {
        let mut proposals = self.proposals.iter();
        let proposal = proposals
            .find(|proposal| proposal.id == id)
            .with_context(|| format!("no plan `{id}`"))?;
        match proposal.status {
            ProposalStatus::Open if proposal.revision == revision => Ok(proposal),
            ProposalStatus::Open => bail!("this plan has changed since you saw it; look at it again"),
            ProposalStatus::Replaced => bail!("there's a newer plan now; look at that one"),
            status => bail!("this plan was already {status}"),
        }
    }

    fn seen_mut(&mut self, id: ProposalId, revision: u32) -> Result<&mut Proposal> {
        self.seen(id, revision)?;
        let mut proposals = self.proposals.iter_mut();
        proposals.find(|proposal| proposal.id == id).context("it was there")
    }

    pub fn edit_proposal(&mut self, id: ProposalId, revision: u32, block: BlockId, edit: ProposalEdit) -> Result<()> {
        let proposal = self.seen_mut(id, revision)?;
        let index = proposal
            .changes
            .iter()
            .position(|change| change.block() == block)
            .with_context(|| format!("the plan changes no block `{block}`"))?;
        match (edit, &mut proposal.changes[index]) {
            (ProposalEdit::LeaveOut, _) => {
                proposal.changes.remove(index);
            }
            (ProposalEdit::Move(to), BlockChange::Add { span, pinned, .. }) => {
                *span = to;
                *pinned = true;
            }
            (ProposalEdit::Move(new), BlockChange::Move { to, pinned, .. }) => {
                *to = new;
                *pinned = true;
            }
            (ProposalEdit::Move(_), BlockChange::Remove { .. }) => {
                bail!("the plan takes this block out; leave that out to keep it")
            }
        }
        proposal.changes.sort_by_key(when);
        proposal.revision += 1;
        Ok(())
    }

    /// Changes a suggested task, or (`change` missing) leaves it out. The rest is worked out again
    /// with [`Plan::redraft`].
    pub fn edit_suggestion(
        &mut self,
        id: ProposalId,
        revision: u32,
        task: TaskId,
        change: Option<(Option<Title>, Option<u32>)>,
    ) -> Result<()> {
        let proposal = self.seen_mut(id, revision)?;
        let index = proposal
            .suggestions
            .iter()
            .position(|suggestion| suggestion.task == task)
            .with_context(|| format!("the plan suggests no task `{task}`"))?;
        match change {
            Some((title, minutes)) => proposal.suggestions[index].edit(title, minutes)?,
            None => {
                proposal.suggestions.remove(index);
                proposal.changes.retain(|change| change.task() != task);
            }
        }
        proposal.revision += 1;
        Ok(())
    }

    /// The same proposal with other changes in it.
    pub fn redraft(&mut self, id: ProposalId, revision: u32, draft: Draft, ways_out: Vec<Limits>) -> Result<()> {
        let proposal = self.seen_mut(id, revision)?;
        proposal.suggestions = draft.suggestions;
        proposal.changes = draft.changes;
        proposal.short = draft.short;
        proposal.ways_out = ways_out;
        proposal.later = draft.later;
        proposal.overdue = draft.overdue;
        proposal.needs = draft.needs;
        Ok(())
    }

    /// Makes the proposal's changes. Whoever calls this has checked that its times are still
    /// free (`Situation::holds`).
    pub fn approve(&mut self, id: ProposalId, revision: u32, now: Timestamp) -> Result<()> {
        let proposal = self.seen_mut(id, revision)?;
        proposal.status = ProposalStatus::Approved;
        proposal.decided_at = Some(now);
        let (changes, suggestions) = (proposal.changes.clone(), proposal.suggestions.clone());
        self.blocks = after(&self.blocks, &changes);
        self.tasks.extend(suggestions.into_iter().map(TaskChange::Accept));
        Ok(())
    }

    /// What's left to plan after a proposal was approved or undone. The user knows, so it isn't
    /// news.
    pub fn settle(&mut self, id: ProposalId, needs: BTreeSet<String>) {
        for proposal in self.proposals.iter_mut().filter(|proposal| proposal.id == id) {
            proposal.needs = needs.clone();
        }
    }

    pub fn decline(&mut self, id: ProposalId, revision: u32, now: Timestamp) -> Result<()> {
        let proposal = self.seen_mut(id, revision)?;
        proposal.status = ProposalStatus::Declined;
        proposal.decided_at = Some(now);
        Ok(())
    }

    /// Takes back the last plan that was approved: the blocks it added go, and those it moved or
    /// took out return. What has begun, or what the user changed since, stays as it is. `free`
    /// says whether a time can be used again.
    pub fn undo(&mut self, now: Timestamp, free: impl Fn(&Self, BlockId, TimeSpan) -> bool) -> Result<ProposalId> {
        let id = self.last_approved().context("there's no plan to undo")?.id;
        let proposal = self.proposals.iter_mut().find(|proposal| proposal.id == id);
        let proposal = proposal.context("there's no plan to undo")?;
        proposal.status = ProposalStatus::Undone;
        proposal.decided_at = Some(now);
        let (changes, suggestions) = (proposal.changes.clone(), proposal.suggestions.clone());
        // What was added goes first, which makes room for what returns.
        for change in &changes {
            if let BlockChange::Add {
                block, span, pinned, ..
            } = *change
                && let Some(block) = self.untouched(block, span, pinned, now)
            {
                block.status = BlockStatus::Removed;
            }
        }
        for change in &changes {
            match *change {
                BlockChange::Move {
                    block,
                    from,
                    to,
                    pinned,
                    ..
                } if from.start() > now.instant()
                    && self.untouched(block, to, pinned, now).is_some()
                    && free(self, block, from) =>
                {
                    self.block(block)?.span = from;
                }
                BlockChange::Remove { block, span, .. } if span.start() > now.instant() && free(self, block, span) => {
                    let block = self.block(block)?;
                    if block.status == BlockStatus::Removed {
                        block.status = BlockStatus::Planned;
                    }
                }
                _ => {}
            }
        }
        // A task that the user has begun, or planned themselves since, stays.
        let in_use = |task| {
            let mut blocks = self.blocks.iter();
            blocks.any(|block| block.task == task && block.status != BlockStatus::Removed)
        };
        let unused: Vec<_> = suggestions.into_iter().filter(|it| !in_use(it.task)).collect();
        self.tasks.extend(unused.into_iter().map(TaskChange::TakeBack));
        Ok(id)
    }

    /// The block, if it's still as a plan left it and hasn't begun.
    fn untouched(&mut self, id: BlockId, span: TimeSpan, pinned: bool, now: Timestamp) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|block| {
            block.id == id
                && block.status == BlockStatus::Planned
                && block.span == span
                && block.pinned == pinned
                && !block.has_begun(now.instant())
        })
    }

    /// Whoever calls this with a new time has checked that it's free.
    pub fn edit_block(&mut self, id: BlockId, edit: BlockEdit, now: Timestamp) -> Result<Block> {
        let block = self.block(id)?;
        if block.status == BlockStatus::Removed {
            bail!("this block isn't in the plan any more");
        }
        match edit {
            BlockEdit::Done => block.status = BlockStatus::Done,
            BlockEdit::Skip => block.status = BlockStatus::Skipped,
            BlockEdit::Drop => block.status = BlockStatus::Dropped,
            BlockEdit::Restore if block.span.end() > now.instant() => block.status = BlockStatus::Planned,
            BlockEdit::Restore => block.status = BlockStatus::Missed,
            BlockEdit::Move(_) if block.status == BlockStatus::Done => bail!("this block is done; it can't be moved"),
            BlockEdit::Move(span) => {
                block.span = span;
                block.status = BlockStatus::Planned;
                block.pinned = true;
            }
        }
        Ok(*block)
    }

    fn block(&mut self, id: BlockId) -> Result<&mut Block> {
        let mut blocks = self.blocks.iter_mut();
        blocks
            .find(|block| block.id == id)
            .with_context(|| format!("no block `{id}`"))
    }
}

/// The blocks as they would be with these changes.
pub fn after(blocks: &[Block], changes: &[BlockChange]) -> Vec<Block> {
    let mut blocks = blocks.to_vec();
    for change in changes {
        let there = blocks.iter_mut().find(|block| block.id == change.block());
        match (*change, there) {
            (BlockChange::Move { to, pinned, .. }, Some(block)) => {
                block.span = to;
                block.pinned = pinned;
            }
            (BlockChange::Remove { .. }, Some(block)) => block.status = BlockStatus::Removed,
            (
                BlockChange::Add {
                    block,
                    task,
                    span,
                    pinned,
                },
                None,
            ) => blocks.push(Block {
                id: block,
                task,
                span,
                status: BlockStatus::Planned,
                pinned,
            }),
            _ => {}
        }
    }
    blocks
}

pub(super) fn when(change: &BlockChange) -> DateTime<Utc> {
    let span = change.new_span().or(change.old_span());
    span.map_or(DateTime::<Utc>::MAX_UTC, TimeSpan::start)
}

/// Where the plan is kept.
#[async_trait]
pub trait PlanRepository: Send + Sync {
    /// Every block, and the latest proposals.
    async fn load(&self) -> Result<Plan>;
    /// Loads, edits and saves in one transaction. Returns the plan as it was saved.
    async fn update(&self, now: Timestamp, edit: Edit<'_, Plan>) -> Result<Plan>;
}
