//! The plan, between the wire format and the domain model.

use anyhow::{Result, bail};
use friday_application::planning::{CalendarState, Cleared, Conflict, NamedLeftover, PlanView, ReviewState};
use friday_application::ports::Choice;
use friday_application::time::to_local;
use friday_domain::planning as domain;
use friday_domain::schedule::TimeSpan;
use friday_domain::work::TaskId;
use friday_protocol::{
    Block, BlockStatus, DaemonMessage, Leftover, LeftoverReason, Plan, PlanCalendar, PlanChange, PlanLimits,
    PlanReview, PlannedLater, Proposal, Question, QuestionOption, Shortage, Suggestion, TimeRange,
};

pub fn plan(view: &PlanView) -> Plan {
    let title = |id: TaskId| view.tasks.get(&id).map(|task| task.title.clone()).unwrap_or_default();
    Plan {
        blocks: view
            .blocks
            .iter()
            .filter_map(|block| {
                let TimeRange { start, end } = range(block.span);
                Some(Block {
                    id: block.id.to_string(),
                    task_id: block.task.to_string(),
                    title: title(block.task),
                    start,
                    end,
                    status: status(block.status)?,
                    chosen: block.pinned,
                    in_calendar: view.in_calendar.contains(&block.id),
                })
            })
            .collect(),
        proposal: view.proposal.as_ref().map(|proposal| Proposal {
            id: proposal.id.to_string(),
            version: proposal.revision,
            suggestions: proposal
                .suggestions
                .iter()
                .map(|suggestion| Suggestion {
                    task_id: suggestion.task.to_string(),
                    title: title(suggestion.task),
                    minutes: suggestion.minutes,
                    is_new: suggestion.new.is_some(),
                    serves: view.serves.get(&suggestion.task).cloned(),
                })
                .collect(),
            changes: proposal
                .changes
                .iter()
                .map(|change| PlanChange {
                    block: change.block().to_string(),
                    task_id: change.task().to_string(),
                    title: title(change.task()),
                    from: change.old_span().map(range),
                    to: change.new_span().map(range),
                })
                .collect(),
            short: proposal
                .short
                .iter()
                .map(|short| Shortage {
                    task_id: short.task.to_string(),
                    title: title(short.task),
                    minutes: short.minutes,
                })
                .collect(),
            ways_out: proposal.ways_out.iter().copied().map(limits).collect(),
            later: proposal
                .later
                .iter()
                .map(|later| PlannedLater {
                    task_id: later.task.to_string(),
                    title: title(later.task),
                    from: later.from.to_string(),
                })
                .collect(),
            overdue: proposal.overdue.iter().copied().map(title).collect(),
            limits: limits(proposal.limits),
            created_at: proposal.created_at.to_string(),
        }),
        can_undo: view.can_undo,
        without_estimate: view.without_estimate as u32,
        calendar: view.calendar.as_ref().map(calendar),
    }
}

pub fn calendar(state: &CalendarState) -> PlanCalendar {
    PlanCalendar {
        problem: state.problem.clone(),
        synced_at: state.synced_at.map(|at| at.to_string()),
        leftovers: state.leftovers as u32,
        asking: state.asking as u32,
    }
}

pub fn leftover(named: &NamedLeftover) -> Leftover {
    let TimeRange { start, end } = range(named.leftover.span);
    Leftover {
        block: named.leftover.block.id.to_string(),
        title: named.title.clone(),
        start,
        end,
        because: named.leftover.removal.map(|removal| match removal {
            domain::Removal::Asks => LeftoverReason::Asks,
            domain::Removal::Kept => LeftoverReason::Kept,
            domain::Removal::Refused => LeftoverReason::Refused,
        }),
    }
}

pub fn cleared(cleared: Cleared) -> DaemonMessage {
    let (question, because) = match cleared {
        Cleared::Gone => (None, None),
        Cleared::Kept => (None, Some(LeftoverReason::Kept)),
        Cleared::Refused => (None, Some(LeftoverReason::Refused)),
        Cleared::Asks { question, asked } => {
            let option = |choice: Choice| QuestionOption {
                value: choice.value,
                label: choice.label,
            };
            // What Google needs back stays here.
            let question = Question {
                id: question.to_string(),
                product: asked.product,
                tool: asked.tool,
                message: asked.message,
                title: asked.title,
                options: asked.options.into_iter().map(option).collect(),
            };
            (Some(question), Some(LeftoverReason::Asks))
        }
    };
    DaemonMessage::Leftover { question, because }
}

pub fn review(state: ReviewState) -> PlanReview {
    PlanReview {
        reviewed_at: state.reviewed_at.map(|at| at.to_string()),
        problem: state.problem,
    }
}

fn range(span: TimeSpan) -> TimeRange {
    TimeRange {
        start: to_local(span.start()),
        end: to_local(span.end()),
    }
}

/// `None` for a block that isn't in the plan any more.
fn status(status: domain::BlockStatus) -> Option<BlockStatus> {
    Some(match status {
        domain::BlockStatus::Planned => BlockStatus::Planned,
        domain::BlockStatus::Done => BlockStatus::Done,
        domain::BlockStatus::Missed => BlockStatus::Missed,
        domain::BlockStatus::Skipped => BlockStatus::Skipped,
        domain::BlockStatus::Dropped => BlockStatus::Dropped,
        domain::BlockStatus::Removed => return None,
    })
}

fn limits(limits: domain::Limits) -> PlanLimits {
    PlanLimits {
        daily_minutes: limits.daily_minutes,
        buffer_hours: limits.buffer_hours,
    }
}

pub fn to_limits(wire: PlanLimits) -> domain::Limits {
    domain::Limits {
        daily_minutes: wire.daily_minutes,
        buffer_hours: wire.buffer_hours,
    }
}

pub fn block_edit(status: BlockStatus) -> Result<domain::BlockEdit> {
    Ok(match status {
        BlockStatus::Planned => domain::BlockEdit::Restore,
        BlockStatus::Done => domain::BlockEdit::Done,
        BlockStatus::Skipped => domain::BlockEdit::Skip,
        BlockStatus::Dropped => domain::BlockEdit::Drop,
        BlockStatus::Missed => bail!("a block is missed when its time passes; say `skipped` to do it another time"),
    })
}

/// A taken time is an answer of its own, with other times to pick from.
pub fn plan_reply(result: Result<PlanView>) -> Result<DaemonMessage> {
    match result {
        Ok(view) => Ok(DaemonMessage::Plan { plan: plan(&view) }),
        Err(err) => match err.downcast::<Conflict>() {
            Ok(conflict) => Ok(DaemonMessage::Conflict {
                with: conflict.with,
                free: conflict.free.into_iter().map(range).collect(),
            }),
            Err(err) => Err(err),
        },
    }
}
