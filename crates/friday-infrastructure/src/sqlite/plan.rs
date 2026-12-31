//! The plan: blocks and proposals.

use std::collections::BTreeSet;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_domain::conversations::PrivateSources;
use friday_domain::planning::{
    Block, BlockChange, BlockCopy, BlockId, BlockStatus, CalendarCopy, CopyStatus, Later, Limits, NewTask, Plan,
    PlanRepository, Proposal, ProposalId, ProposalStatus, Removal, Review, Shortage, Suggestion, Target, TaskChange,
};
use friday_domain::schedule::{EventId, TimeSpan};
use friday_domain::work::{DueDate, Edit, GoalId, Priority, Task, TaskId, parse_date};
use friday_domain::{Timestamp, Title};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::work::{find_task, save_task};
use super::{Database, read, read_optional, timestamp};

/// How many proposals are loaded: the open one, and enough to undo the last few.
const PROPOSALS: u32 = 20;

/// What `proposals.content` holds.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Content {
    changes: Vec<Change>,
    short: Vec<Short>,
    ways_out: Vec<Allowed>,
    later: Vec<Starts>,
    overdue: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Change {
    block: String,
    task: String,
    /// `[start, end]`. Missing for a new block.
    from: Option<[String; 2]>,
    /// Missing for one that's taken out.
    to: Option<[String; 2]>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Serialize, Deserialize)]
struct Short {
    task: String,
    minutes: u32,
}

#[derive(Serialize, Deserialize)]
struct Allowed {
    daily_minutes: Option<u32>,
    buffer_hours: Option<u32>,
}

#[derive(Serialize, Deserialize)]
struct Starts {
    task: String,
    from: String,
}

/// What `proposals.suggestions` holds a list of.
#[derive(Serialize, Deserialize)]
struct Suggested {
    /// `goal`, `event` or `task`.
    kind: String,
    /// The id of that.
    target: String,
    task: String,
    minutes: u32,
    /// Missing for an estimate.
    new: Option<New>,
}

#[derive(Serialize, Deserialize)]
struct New {
    title: String,
    priority: u8,
    due: Option<String>,
    private: String,
}

impl Suggested {
    fn of(suggestion: &Suggestion) -> Self {
        let (kind, target) = match suggestion.target {
            Target::Goal(id) => ("goal", id.to_string()),
            Target::Event(id) => ("event", id.to_string()),
            Target::Task(id) => ("task", id.to_string()),
        };
        Self {
            kind: kind.into(),
            target,
            task: suggestion.task.to_string(),
            minutes: suggestion.minutes,
            new: suggestion.new.as_ref().map(|new| New {
                title: new.title.to_string(),
                priority: new.priority.value(),
                due: new.due.map(|due| due.to_string()),
                private: new.private.to_string(),
            }),
        }
    }

    fn read(&self) -> Result<Suggestion> {
        let new = |new: &New| -> Result<_> {
            Ok(NewTask {
                title: Title::new(&new.title)?,
                priority: Priority::new(new.priority)?,
                due: new.due.as_deref().map(DueDate::parse).transpose()?,
                private: PrivateSources::parse(&new.private),
            })
        };
        Ok(Suggestion {
            target: match self.kind.as_str() {
                "goal" => Target::Goal(GoalId::parse(&self.target)?),
                "event" => Target::Event(EventId::parse(&self.target)?),
                "task" => Target::Task(TaskId::parse(&self.target)?),
                other => bail!("a suggestion for a `{other}`"),
            },
            task: TaskId::parse(&self.task)?,
            minutes: self.minutes,
            new: self.new.as_ref().map(new).transpose()?,
        })
    }
}

fn suggestions(text: &str) -> Result<Vec<Suggestion>> {
    let saved: Vec<Suggested> = serde_json::from_str(text)?;
    saved.iter().map(Suggested::read).collect()
}

fn times(span: TimeSpan) -> [String; 2] {
    [span.start(), span.end()].map(|at| Timestamp::new(at).to_string())
}

fn span([start, end]: &[String; 2]) -> Result<TimeSpan> {
    TimeSpan::new(Timestamp::parse(start)?.instant(), Timestamp::parse(end)?.instant())
}

impl Content {
    fn of(proposal: &Proposal) -> Self {
        let pinned = |change: &BlockChange| {
            matches!(
                change,
                BlockChange::Add { pinned: true, .. } | BlockChange::Move { pinned: true, .. }
            )
        };
        Self {
            changes: proposal
                .changes
                .iter()
                .map(|change| Change {
                    block: change.block().to_string(),
                    task: change.task().to_string(),
                    from: change.old_span().map(times),
                    to: change.new_span().map(times),
                    pinned: pinned(change),
                })
                .collect(),
            short: proposal
                .short
                .iter()
                .map(|short| Short {
                    task: short.task.to_string(),
                    minutes: short.minutes,
                })
                .collect(),
            ways_out: proposal
                .ways_out
                .iter()
                .map(|way| Allowed {
                    daily_minutes: way.daily_minutes,
                    buffer_hours: way.buffer_hours,
                })
                .collect(),
            later: proposal
                .later
                .iter()
                .map(|later| Starts {
                    task: later.task.to_string(),
                    from: later.from.to_string(),
                })
                .collect(),
            overdue: proposal.overdue.iter().map(TaskId::to_string).collect(),
        }
    }
}

fn change(saved: &Change) -> Result<BlockChange> {
    let (block, task) = (BlockId::parse(&saved.block)?, TaskId::parse(&saved.task)?);
    let pinned = saved.pinned;
    Ok(match (&saved.from, &saved.to) {
        (None, Some(to)) => BlockChange::Add {
            block,
            task,
            span: span(to)?,
            pinned,
        },
        (Some(from), Some(to)) => BlockChange::Move {
            block,
            task,
            from: span(from)?,
            to: span(to)?,
            pinned,
        },
        (from, None) => BlockChange::Remove {
            block,
            task,
            span: span(from.as_ref().context("a change without a time")?)?,
        },
    })
}

fn block_row(row: &Row<'_>) -> rusqlite::Result<Block> {
    let times = [row.get(2)?, row.get(3)?];
    Ok(Block {
        id: read(row.get(0)?, BlockId::parse)?,
        task: read(row.get(1)?, TaskId::parse)?,
        span: read(String::new(), |_| span(&times))?,
        status: read(row.get(4)?, BlockStatus::parse)?,
        pinned: row.get(5)?,
    })
}

fn proposal_row(row: &Row<'_>) -> rusqlite::Result<Proposal> {
    let content: Content = read(row.get(5)?, |text| Ok(serde_json::from_str(text)?))?;
    let list = |ids: &[String]| ids.iter().map(|id| TaskId::parse(id)).collect::<Result<Vec<_>>>();
    let parsed = |_: &str| -> Result<_> {
        Ok((
            content.changes.iter().map(change).collect::<Result<Vec<_>>>()?,
            content
                .short
                .iter()
                .map(|short| {
                    Ok(Shortage {
                        task: TaskId::parse(&short.task)?,
                        minutes: short.minutes,
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            content
                .later
                .iter()
                .map(|later| {
                    Ok(Later {
                        task: TaskId::parse(&later.task)?,
                        from: parse_date(&later.from)?,
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            list(&content.overdue)?,
        ))
    };
    let (changes, short, later, overdue) = read(String::new(), parsed)?;
    let allowed = |way: &Allowed| Limits {
        daily_minutes: way.daily_minutes,
        buffer_hours: way.buffer_hours,
    };
    Ok(Proposal {
        id: read(row.get(0)?, ProposalId::parse)?,
        revision: row.get(1)?,
        status: read(row.get(2)?, ProposalStatus::parse)?,
        limits: Limits {
            daily_minutes: row.get(3)?,
            buffer_hours: row.get(4)?,
        },
        suggestions: read(row.get(9)?, suggestions)?,
        changes,
        short,
        ways_out: content.ways_out.iter().map(allowed).collect(),
        later,
        overdue,
        needs: read(row.get(6)?, |text| Ok(serde_json::from_str::<BTreeSet<String>>(text)?))?,
        created_at: timestamp(row.get(7)?)?,
        decided_at: read_optional(row.get(8)?, Timestamp::parse)?,
    })
}

fn load(db: &Connection) -> Result<Plan> {
    let blocks = db
        .prepare("SELECT id, task_id, starts_at, ends_at, status, pinned FROM blocks ORDER BY starts_at, id")?
        .query_map([], block_row)?
        .collect::<rusqlite::Result<_>>()?;
    let mut proposals: Vec<_> = db
        .prepare(
            "SELECT id, revision, status, daily_minutes, buffer_hours, content, needs, created_at, decided_at,
                    suggestions
             FROM proposals ORDER BY number DESC LIMIT ?1",
        )?
        .query_map([PROPOSALS], proposal_row)?
        .collect::<rusqlite::Result<_>>()?;
    proposals.reverse();
    Ok(Plan::restore(blocks, proposals, load_copy(db)?, load_review(db)?))
}

fn load_review(db: &Connection) -> Result<Review> {
    let mut review = db.query_row(
        "SELECT night, reviewed_at, calls, problem FROM plan_review",
        [],
        |row| {
            Ok(Review {
                night: read_optional(row.get(0)?, parse_date)?,
                reviewed_at: read_optional(row.get(1)?, Timestamp::parse)?,
                calls: row.get(2)?,
                problem: row.get(3)?,
                known: BTreeSet::new(),
            })
        },
    )?;
    review.known = db
        .prepare("SELECT item FROM plan_known")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(review)
}

fn save_review(db: &Connection, before: &Review, now: &Review) -> Result<()> {
    if before == now {
        return Ok(());
    }
    db.execute(
        "UPDATE plan_review SET night = ?1, reviewed_at = ?2, calls = ?3, problem = ?4",
        params![
            now.night.map(|night| night.to_string()),
            now.reviewed_at.map(|at| at.to_string()),
            now.calls,
            now.problem,
        ],
    )?;
    for item in now.known.difference(&before.known) {
        db.execute("INSERT OR IGNORE INTO plan_known (item) VALUES (?1)", [item])?;
    }
    Ok(())
}

fn copy_row(row: &Row<'_>) -> rusqlite::Result<BlockCopy> {
    let times = [row.get(3)?, row.get(4)?];
    Ok(BlockCopy {
        block: read(row.get(0)?, BlockId::parse)?,
        entry: row.get(1)?,
        status: read(row.get(2)?, CopyStatus::parse)?,
        span: read(String::new(), |_| span(&times))?,
        writing: read_optional(row.get(5)?, |text| span(&serde_json::from_str(text)?))?,
        tried_at: timestamp(row.get(6)?)?,
        ours: row.get(7)?,
        removal: read_optional(row.get(8)?, Removal::parse)?,
    })
}

fn load_copy(db: &Connection) -> Result<Option<CalendarCopy>> {
    let on = db
        .query_row("SELECT calendar_id, problem, synced_at FROM plan_calendar", [], |row| {
            Ok(CalendarCopy {
                calendar: row.get(0)?,
                problem: row.get(1)?,
                synced_at: read_optional(row.get(2)?, Timestamp::parse)?,
                copies: Vec::new(),
            })
        })
        .optional()?;
    let Some(mut copy) = on else { return Ok(None) };
    copy.copies = db
        .prepare(
            "SELECT block_id, entry_id, status, starts_at, ends_at, writing, tried_at, ours, removal
             FROM block_copies",
        )?
        .query_map([], copy_row)?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(copy))
}

fn save_copy(db: &Connection, before: Option<&CalendarCopy>, now: Option<&CalendarCopy>) -> Result<()> {
    if before == now {
        return Ok(());
    }
    // Another calendar, or none.
    let is_same = before.map(|copy| &copy.calendar) == now.map(|copy| &copy.calendar);
    if !is_same {
        db.execute("DELETE FROM block_copies", [])?;
        db.execute("DELETE FROM plan_calendar", [])?;
    }
    let Some(now) = now else { return Ok(()) };
    db.execute(
        "INSERT INTO plan_calendar (only, calendar_id, problem, synced_at) VALUES (1, ?1, ?2, ?3)
         ON CONFLICT (only) DO UPDATE SET problem = ?2, synced_at = ?3",
        params![now.calendar, now.problem, now.synced_at.map(|at| at.to_string())],
    )?;
    let known = before.filter(|_| is_same).map(|copy| &copy.copies);
    for copy in &now.copies {
        if known.is_some_and(|known| known.contains(copy)) {
            continue;
        }
        let [start, end] = times(copy.span);
        let writing = copy
            .writing
            .map(|span| serde_json::to_string(&times(span)))
            .transpose()?;
        db.execute(
            "INSERT INTO block_copies (block_id, entry_id, status, starts_at, ends_at, writing, tried_at, ours,
                 removal)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (block_id) DO UPDATE SET entry_id = ?2, status = ?3, starts_at = ?4, ends_at = ?5,
                 writing = ?6, tried_at = ?7, ours = ?8, removal = ?9",
            params![
                copy.block.to_string(),
                copy.entry,
                copy.status.as_str(),
                start,
                end,
                writing,
                copy.tried_at.to_string(),
                copy.ours,
                copy.removal.map(Removal::as_str),
            ],
        )?;
    }
    Ok(())
}

fn save_block(db: &Connection, block: &Block, now: Timestamp) -> Result<()> {
    let [start, end] = times(block.span);
    db.execute(
        "INSERT INTO blocks (id, task_id, starts_at, ends_at, status, pinned, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
         ON CONFLICT (id) DO UPDATE SET starts_at = ?3, ends_at = ?4, status = ?5, pinned = ?6, updated_at = ?7",
        params![
            block.id.to_string(),
            block.task.to_string(),
            start,
            end,
            block.status.as_str(),
            block.pinned,
            now.to_string(),
        ],
    )?;
    Ok(())
}

fn save_proposal(db: &Connection, proposal: &Proposal) -> Result<()> {
    db.execute(
        "INSERT INTO proposals (id, revision, status, daily_minutes, buffer_hours, content, needs, created_at,
                                decided_at, suggestions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (id) DO UPDATE SET revision = ?2, status = ?3, content = ?6, needs = ?7, decided_at = ?9,
             suggestions = ?10",
        params![
            proposal.id.to_string(),
            proposal.revision,
            proposal.status.as_str(),
            proposal.limits.daily_minutes,
            proposal.limits.buffer_hours,
            serde_json::to_string(&Content::of(proposal))?,
            serde_json::to_string(&proposal.needs)?,
            proposal.created_at.to_string(),
            proposal.decided_at.map(|at| at.to_string()),
            serde_json::to_string(&proposal.suggestions.iter().map(Suggested::of).collect::<Vec<_>>())?,
        ],
    )?;
    Ok(())
}

fn save_task_change(db: &Connection, change: &TaskChange, now: Timestamp) -> Result<()> {
    let (suggestion, accepted) = match change {
        TaskChange::Accept(suggestion) => (suggestion, true),
        TaskChange::TakeBack(suggestion) => (suggestion, false),
    };
    if accepted && let Some(task) = Task::suggested(suggestion, now) {
        return save_task(db, &task);
    }
    // Loaded here and not earlier, so an edit made meanwhile isn't lost.
    let Some(mut task) = find_task(db, suggestion.task)? else {
        return Ok(());
    };
    match accepted {
        true => task.accept(suggestion, now),
        false => task.take_back(suggestion, now),
    }
    save_task(db, &task)
}

#[async_trait]
impl PlanRepository for Database {
    async fn load(&self) -> Result<Plan> {
        load(&self.db())
    }

    async fn update(&self, now: Timestamp, edit: Edit<'_, Plan>) -> Result<Plan> {
        self.write(|tx| {
            let before = load(tx)?;
            let mut plan = before.clone();
            edit(&mut plan)?;
            // Blocks refer to their tasks, so those come first.
            for change in plan.task_changes() {
                save_task_change(tx, change, now)?;
            }
            for block in plan.blocks().iter().filter(|block| !before.blocks().contains(block)) {
                save_block(tx, block, now)?;
            }
            // Those that close come before the one that opens.
            for proposal in plan.proposals().iter().filter(|it| !before.proposals().contains(it)) {
                save_proposal(tx, proposal)?;
            }
            save_copy(tx, before.copy(), plan.copy())?;
            save_review(tx, before.review(), plan.review())?;
            Ok(plan)
        })
    }
}
