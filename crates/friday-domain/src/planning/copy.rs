//! Copying the plan to a calendar of the user's: what to write there next, and what it means when
//! something there isn't as Friday left it. Nothing here writes. A write that broke off halfway,
//! or was done twice, ends with one copy of each block all the same
//! (docs/decisions/0033-the-plan-in-google-calendar.md).
//!
//! The copy of a block that goes out of the plan is marked first, and then deleted. Until it's gone,
//! it's a leftover (docs/decisions/0038-friday-deletes-her-own-events.md).

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, TimeDelta, Utc};

use super::plan::{Block, BlockEdit, BlockId, BlockStatus, Plan};
use crate::schedule::TimeSpan;
use crate::shared::{Timestamp, named_enum, typed_id};

/// Comes before the block's id in the description of its copy.
const MARK: &str = "friday-block-";
/// Comes before the title of a block that isn't planned any more, until its event is deleted.
const NOT_PLANNED: &str = "Not planned any more: ";
/// How long to wait before writing again what may have been written. By then, it's in the list.
const TIME_TO_APPEAR: TimeDelta = TimeDelta::minutes(2);
/// How long after a block the user can still move its copy.
const TIME_TO_MOVE: TimeDelta = TimeDelta::days(7);
/// How far after the last block to look for copies that Friday lost track of.
const TIME_TO_LOOK: TimeDelta = TimeDelta::weeks(4);
/// How far Google's clock and this computer's can be apart.
const CLOCKS: TimeDelta = TimeDelta::minutes(1);
const LONGEST: TimeDelta = TimeDelta::hours(24);

typed_id!(
    /// One time that Google asked the user something. The answer has to name it.
    QuestionId
);

named_enum!(CopyStatus {
    Planned = "planned",
    /// It says that its block isn't planned any more.
    Retired = "retired",
    /// The user deleted it, or Friday did after it was retired.
    Deleted = "deleted",
});

named_enum!(
    /// Why a retired copy is still there, after Friday tried to delete it.
    Removal {
    /// Google wants the user to say yes, and they haven't answered.
    Asks = "asks",
    /// The user said no, or made the event their own.
    Kept = "kept",
    /// Google doesn't let programs like Friday do it.
    Refused = "refused",
});

/// The plan's calendar, while the user has it on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarCopy {
    /// Its id. Friday writes nowhere else.
    pub calendar: String,
    /// Why the last try failed.
    pub problem: Option<String>,
    /// When it was last as the plan says.
    pub synced_at: Option<Timestamp>,
    pub copies: Vec<BlockCopy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCopy {
    pub block: BlockId,
    /// Its id in the calendar. Missing until the calendar said that it's there.
    pub entry: Option<String>,
    pub status: CopyStatus,
    /// When it is, as far as Friday knows.
    pub span: TimeSpan,
    /// A time that Friday began to write, and hasn't heard back about.
    pub writing: Option<TimeSpan>,
    pub tried_at: Timestamp,
    /// Friday made it: Google gave her its id then, or it appeared right after she tried. One that
    /// was only found by its note could be a copy that the user made, so she never deletes it.
    pub ours: bool,
    /// Only for a retired one.
    pub removal: Option<Removal>,
}

/// The event of a block that isn't planned any more, which is still in the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub block: Block,
    pub entry: String,
    /// When it is there.
    pub span: TimeSpan,
    /// `None` if Friday hasn't tried to delete it yet.
    pub removal: Option<Removal>,
}

/// An event in the plan's calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    /// The one that its description names.
    pub block: Option<BlockId>,
    /// Missing for events that take whole days.
    pub span: Option<TimeSpan>,
    /// Its title says that it isn't planned any more.
    pub retired: bool,
    pub created: Option<DateTime<Utc>>,
}

/// What to look at before writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    /// Every event in here...
    pub span: TimeSpan,
    /// ...and these, wherever they are now.
    pub entries: Vec<String>,
}

/// What's there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub entries: Vec<Entry>,
    /// Those of [`Watch::entries`] that were deleted.
    pub deleted: Vec<String>,
}

/// Something to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub block: Block,
    pub kind: WriteKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteKind {
    Create,
    /// Gives the entry the block's time.
    Move(String),
    /// Says that it isn't planned any more.
    Retire(String),
    /// Says that it is, after all.
    Restore(String),
}

/// What the description of a block's copy says.
pub fn copy_note(block: BlockId) -> String {
    format!("Planned by Friday. You can move or delete this, and Friday will follow.\n{MARK}{block}")
}

/// The block whose copy has this description.
pub fn copied_block(description: &str) -> Option<BlockId> {
    let (_, id) = description.split_once(MARK)?;
    BlockId::parse(id.get(..36)?).ok()
}

/// The title of a copy whose block isn't planned any more.
pub fn retired_title(title: &str) -> String {
    format!("{NOT_PLANNED}{title}")
}

pub fn is_retired_title(title: &str) -> bool {
    title.starts_with(NOT_PLANNED)
}

/// It was taken out of the plan, by whoever.
fn is_out(status: BlockStatus) -> bool {
    matches!(
        status,
        BlockStatus::Removed | BlockStatus::Skipped | BlockStatus::Dropped
    )
}

impl BlockCopy {
    /// Friday wrote it, but can't tell yet whether that worked.
    fn is_uncertain(&self, now: DateTime<Utc>) -> bool {
        self.entry.is_none() && self.tried_at.instant() + TIME_TO_APPEAR > now
    }
}

impl Plan {
    /// The calendar that the plan is copied to, if the user wants that.
    pub fn copy(&self) -> Option<&CalendarCopy> {
        self.copy.as_ref()
    }

    /// From now on, the plan is copied to this calendar.
    pub fn copy_to(&mut self, calendar: String) {
        if self.copy.as_ref().is_some_and(|copy| copy.calendar == calendar) {
            return;
        }
        self.copy = Some(CalendarCopy {
            calendar,
            problem: None,
            synced_at: None,
            copies: Vec::new(),
        });
    }

    /// What was written stays in the calendar. If copying starts again, it's found by its note.
    pub fn stop_copying(&mut self) {
        self.copy = None;
    }

    /// How the last try went.
    pub fn copied(&mut self, problem: Option<String>, now: Timestamp) {
        if let Some(copy) = &mut self.copy {
            if problem.is_none() {
                copy.synced_at = Some(now);
            }
            copy.problem = problem;
        }
    }

    /// The blocks that are in the calendar, at the time that they have here.
    pub fn in_calendar(&self) -> HashSet<BlockId> {
        let copies = self.copy.iter().flat_map(|copy| &copy.copies);
        let there = copies.filter(|copy| copy.entry.is_some() && copy.status == CopyStatus::Planned);
        there
            .filter(|copy| {
                let mut blocks = self.blocks.iter();
                blocks.any(|block| block.id == copy.block && block.span == copy.span)
            })
            .map(|copy| copy.block)
            .collect()
    }

    /// Whether an event that was read from one of the user's calendars is one that Friday wrote.
    /// `description` can hold anything, so only the note of a block that exists counts.
    pub fn is_own_copy(&self, entry: &str, description: &str) -> bool {
        let mut copies = self.copy.iter().flat_map(|copy| &copy.copies);
        let known = |id| self.blocks.iter().any(|block| block.id == id);
        copies.any(|copy| copy.entry.as_deref() == Some(entry)) || copied_block(description).is_some_and(known)
    }

    /// What to look at before writing. `None` if there's nothing to write, and nothing that the
    /// user could have changed.
    pub fn watch(&self, now: DateTime<Utc>) -> Option<Watch> {
        let copy = self.copy.as_ref()?;
        let mut last = None;
        let mut entries = Vec::new();
        for block in &self.blocks {
            let ahead = block.is_ahead(now);
            let there = copy.copies.iter().find(|copy| copy.block == block.id);
            if ahead {
                last = last.max(Some(block.span.end()));
            }
            let Some(there) = there else { continue };
            let can_move = matches!(block.status, BlockStatus::Planned | BlockStatus::Missed)
                && there.span.end() + TIME_TO_MOVE > now;
            let is_live = there.status == CopyStatus::Planned && (can_move || there.span.end() > now);
            // The user may have deleted it by hand.
            let is_leftover = there.status == CopyStatus::Retired && there.span.end() + TIME_TO_MOVE > now;
            match &there.entry {
                Some(entry) if ahead || is_live || is_leftover => entries.push(entry.clone()),
                None if there.span.end() > now => last = last.max(Some(there.span.end())),
                _ => {}
            }
        }
        // Copies from the last time that this was on can be anywhere.
        let is_new = copy.synced_at.is_none();
        if last.is_none() && entries.is_empty() && !is_new {
            return None;
        }
        let end = last.unwrap_or(now).max(now) + TIME_TO_LOOK;
        let span = TimeSpan::new(now - TIME_TO_MOVE, end).ok()?;
        Some(Watch { span, entries })
    }

    /// Takes over what the user changed in the calendar: a block goes where they moved its copy,
    /// and isn't done then if they deleted it. Also finds what a write that broke off had written.
    pub fn observe(&mut self, seen: &Seen, now: Timestamp) {
        let Some(copy) = &mut self.copy else { return };
        let mut moved = Vec::new();
        let mut deleted = Vec::new();
        for entry in &seen.entries {
            let known = copy
                .copies
                .iter()
                .position(|copy| copy.entry.as_ref() == Some(&entry.id));
            if let Some(known) = known {
                let copy = &mut copy.copies[known];
                if let Some(span) = entry.span.filter(|span| *span != copy.span) {
                    if copy.writing != Some(span) && copy.status == CopyStatus::Planned {
                        moved.push((copy.block, span));
                    }
                    copy.span = span;
                }
                if entry.retired && copy.status == CopyStatus::Planned {
                    copy.status = CopyStatus::Retired;
                }
                copy.writing = None;
                continue;
            }
            let Some(block) = self.blocks.iter().find(|block| Some(block.id) == entry.block) else {
                continue;
            };
            let found = BlockCopy {
                block: block.id,
                entry: Some(entry.id.clone()),
                status: match entry.retired {
                    true => CopyStatus::Retired,
                    false => CopyStatus::Planned,
                },
                span: entry.span.unwrap_or(block.span),
                writing: None,
                tried_at: now,
                ours: false,
                removal: None,
            };
            match copy.copies.iter_mut().find(|copy| copy.block == block.id) {
                None => copy.copies.push(found),
                Some(copy) if copy.entry.is_none() => {
                    let names_it = |other: &&Entry| other.block == Some(copy.block);
                    let is_alone = seen.entries.iter().filter(names_it).count() == 1;
                    let is_new = entry.created.is_some_and(|at| at + CLOCKS >= copy.tried_at.instant());
                    *copy = BlockCopy {
                        ours: is_alone && is_new,
                        ..found
                    };
                }
                // One that the user made from the copy. It's theirs.
                Some(_) => {}
            }
        }
        for copy in &mut copy.copies {
            if copy.entry.as_ref().is_some_and(|entry| seen.deleted.contains(entry)) {
                if copy.status == CopyStatus::Planned {
                    deleted.push(copy.block);
                }
                copy.status = CopyStatus::Deleted;
                copy.writing = None;
            }
        }
        for block in &mut self.blocks {
            if deleted.contains(&block.id) && block.is_ahead(now.instant()) {
                block.status = BlockStatus::Skipped;
            }
        }
        for (block, span) in moved {
            let is_open = |it: &&Block| {
                it.id == block && matches!(it.status, BlockStatus::Planned | BlockStatus::Missed) && it.span != span
            };
            if span.length() <= LONGEST && self.blocks.iter().any(|it| is_open(&it)) {
                // It exists and isn't done, so this can't fail.
                let _ = self.edit_block(block, BlockEdit::Move(span), now);
            }
        }
    }

    /// What to write now, so that the calendar says what the plan says.
    pub fn writes(&self, now: DateTime<Utc>) -> Vec<Write> {
        let Some(copy) = &self.copy else { return Vec::new() };
        let kind = |block: &Block| {
            let ahead = block.is_ahead(now);
            let there = copy.copies.iter().find(|copy| copy.block == block.id);
            let Some(there) = there else {
                return ahead.then_some(WriteKind::Create);
            };
            let Some(entry) = there.entry.clone() else {
                return (ahead && !there.is_uncertain(now)).then_some(WriteKind::Create);
            };
            match there.status {
                CopyStatus::Planned if ahead && there.span != block.span => Some(WriteKind::Move(entry)),
                CopyStatus::Planned if is_out(block.status) && there.span.end() > now => Some(WriteKind::Retire(entry)),
                CopyStatus::Retired if ahead => Some(WriteKind::Restore(entry)),
                // The user took it out, and then put the block back in the plan.
                CopyStatus::Deleted if ahead => Some(WriteKind::Create),
                _ => None,
            }
        };
        let write = |block: &Block| kind(block).map(|kind| Write { block: *block, kind });
        self.blocks.iter().filter_map(write).collect()
    }

    /// Something may have been written that can't be seen yet.
    pub fn is_uncertain(&self, now: DateTime<Utc>) -> bool {
        let mut copies = self.copy.iter().flat_map(|copy| &copy.copies);
        copies.any(|copy| copy.is_uncertain(now))
    }

    /// Call this before writing, and save it: if Friday stops halfway, she'll know what to look
    /// for. Fails if it isn't what the plan says any more.
    pub fn begin(&mut self, write: &Write, now: Timestamp) -> Result<()> {
        if !self.writes(now.instant()).contains(write) {
            bail!("the plan has changed meanwhile");
        }
        let copies = &mut self.copy.as_mut().context("copying is off")?.copies;
        let known = copies.iter_mut().find(|copy| copy.block == write.block.id);
        match (known, &write.kind) {
            (Some(copy), WriteKind::Move(_) | WriteKind::Restore(_)) => copy.writing = Some(write.block.span),
            (Some(_), WriteKind::Retire(_)) => {}
            (known, _) => {
                let new = BlockCopy {
                    block: write.block.id,
                    entry: None,
                    status: CopyStatus::Planned,
                    span: write.block.span,
                    writing: Some(write.block.span),
                    tried_at: now,
                    ours: false,
                    removal: None,
                };
                match known {
                    Some(copy) => *copy = new,
                    None => copies.push(new),
                }
            }
        }
        Ok(())
    }

    /// The calendar said that it was written, as `entry`.
    pub fn finish(&mut self, write: &Write, entry: String) {
        let copies = self.copy.iter_mut().flat_map(|copy| &mut copy.copies);
        for copy in copies.filter(|copy| copy.block == write.block.id) {
            copy.entry = Some(entry.clone());
            copy.writing = None;
            copy.removal = None;
            copy.ours |= write.kind == WriteKind::Create;
            copy.status = match write.kind {
                WriteKind::Retire(_) => CopyStatus::Retired,
                _ => CopyStatus::Planned,
            };
            if !matches!(write.kind, WriteKind::Retire(_)) {
                copy.span = write.block.span;
            }
        }
    }

    /// The events that Friday may delete, in order of time: hers, marked as not planned any more,
    /// and of a block that's out of the plan.
    pub fn leftovers(&self) -> Vec<Leftover> {
        let copies = self.copy.iter().flat_map(|copy| &copy.copies);
        let leftover = |copy: &BlockCopy| {
            let block = *self.blocks.iter().find(|block| block.id == copy.block)?;
            let may = copy.status == CopyStatus::Retired && copy.ours && is_out(block.status);
            Some(Leftover {
                block,
                entry: copy.entry.clone().filter(|_| may)?,
                span: copy.span,
                removal: copy.removal,
            })
        };
        let mut leftovers: Vec<_> = copies.filter_map(leftover).collect();
        leftovers.sort_by_key(|leftover| leftover.span.start());
        leftovers
    }

    /// How deleting a leftover went: `None` if it's gone. One that isn't a leftover any more stays
    /// as it is.
    pub fn cleared(&mut self, leftover: &Leftover, removal: Option<Removal>) {
        let copies = self.copy.iter_mut().flat_map(|copy| &mut copy.copies);
        let is_it = |copy: &&mut BlockCopy| {
            copy.block == leftover.block.id
                && copy.entry.as_ref() == Some(&leftover.entry)
                && copy.status == CopyStatus::Retired
        };
        for copy in copies.filter(is_it) {
            copy.removal = removal;
            if removal.is_none() {
                copy.status = CopyStatus::Deleted;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::TaskId;

    fn at(hours: i64) -> DateTime<Utc> {
        "2027-01-11T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + TimeDelta::hours(hours)
    }

    fn span(from: i64) -> TimeSpan {
        TimeSpan::new(at(from), at(from + 1)).unwrap()
    }

    fn block(from: i64) -> Block {
        Block {
            id: BlockId::new(),
            task: TaskId::new(),
            span: span(from),
            status: BlockStatus::Planned,
            pinned: false,
        }
    }

    /// A calendar with a mind of its own.
    #[derive(Default)]
    struct Calendar {
        entries: Vec<Entry>,
        made: usize,
    }

    impl Calendar {
        fn seen(&self, plan: &Plan, now: i64) -> Option<Seen> {
            let watch = plan.watch(at(now))?;
            let is_there = |id: &String| self.entries.iter().any(|entry| entry.id == *id);
            let entries = self.entries.iter().filter(|entry| {
                watch.entries.contains(&entry.id) || entry.span.is_some_and(|span| span.overlaps(watch.span))
            });
            Some(Seen {
                entries: entries.cloned().collect(),
                deleted: watch.entries.iter().filter(|id| !is_there(id)).cloned().collect(),
            })
        }

        fn write(&mut self, write: &Write) -> String {
            let found =
                |id: &String, entries: &mut Vec<Entry>| entries.iter().position(|entry| entry.id == *id).unwrap();
            match &write.kind {
                WriteKind::Create => {
                    self.made += 1;
                    let id = format!("entry{}", self.made);
                    self.entries.push(Entry {
                        id: id.clone(),
                        block: Some(write.block.id),
                        span: Some(write.block.span),
                        retired: false,
                        created: Some(at(0)),
                    });
                    id
                }
                WriteKind::Move(id) | WriteKind::Restore(id) => {
                    let index = found(id, &mut self.entries);
                    self.entries[index].span = Some(write.block.span);
                    self.entries[index].retired = false;
                    id.clone()
                }
                WriteKind::Retire(id) => {
                    let index = found(id, &mut self.entries);
                    self.entries[index].retired = true;
                    id.clone()
                }
            }
        }

        fn sync(&mut self, plan: &mut Plan, now: i64) -> usize {
            if let Some(seen) = self.seen(plan, now) {
                plan.observe(&seen, Timestamp::new(at(now)));
            }
            let writes = plan.writes(at(now));
            for write in &writes {
                plan.begin(write, Timestamp::new(at(now))).unwrap();
                let entry = self.write(write);
                plan.finish(write, entry);
            }
            plan.copied(None, Timestamp::new(at(now)));
            writes.len()
        }
    }

    fn plan(blocks: Vec<Block>) -> Plan {
        let mut plan = Plan::restore(blocks, Vec::new(), None, Default::default());
        plan.copy_to("friday".into());
        plan
    }

    #[test]
    fn nothing_is_written_while_its_off_or_twice() {
        let mut off = Plan::restore(vec![block(10)], Vec::new(), None, Default::default());
        let mut calendar = Calendar::default();
        assert_eq!(calendar.sync(&mut off, 0), 0);

        let mut plan = plan(vec![block(10), block(12)]);
        assert_eq!(calendar.sync(&mut plan, 0), 2);
        assert_eq!(calendar.sync(&mut plan, 0), 0);
        assert_eq!(calendar.entries.len(), 2);
        assert_eq!(plan.in_calendar().len(), 2);
        // Blocks that ended are history, and there's nothing left to ask the calendar.
        assert_eq!(calendar.sync(&mut plan, 24 * 9), 0);
        assert_eq!(plan.watch(at(24 * 9)), None);
    }

    #[test]
    fn a_write_that_broke_off_is_found_and_not_done_again() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        let write = plan.writes(at(0)).remove(0);
        plan.begin(&write, Timestamp::new(at(0))).unwrap();
        calendar.write(&write); // and then Friday stopped
        assert_eq!(calendar.sync(&mut plan, 1), 0);
        assert_eq!(calendar.entries.len(), 1);
        assert_eq!(plan.in_calendar().len(), 1);
        plan.blocks[0].status = BlockStatus::Removed;
        calendar.sync(&mut plan, 1);
        assert_eq!(plan.leftovers().len(), 1, "and it's still hers");
    }

    #[test]
    fn an_event_that_was_there_before_friday_tried_isnt_hers() {
        let made_before = |events: usize, created: i64| {
            let mut calendar = Calendar::default();
            let mut plan = plan(vec![block(10)]);
            let write = plan.writes(at(5)).remove(0);
            plan.begin(&write, Timestamp::new(at(5))).unwrap();
            for _ in 0..events {
                calendar.write(&write);
            }
            calendar.entries[0].created = Some(at(created));
            calendar.sync(&mut plan, 6);
            plan.blocks[0].status = BlockStatus::Removed;
            calendar.sync(&mut plan, 6);
            plan.leftovers().len()
        };
        assert_eq!(made_before(1, 5), 1);
        assert_eq!(made_before(1, 4), 0);
        assert_eq!(made_before(2, 5), 0, "which one is it?");
    }

    #[test]
    fn one_that_never_arrived_is_written_again_but_not_at_once() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        let write = plan.writes(at(0)).remove(0);
        plan.begin(&write, Timestamp::new(at(0))).unwrap();
        assert!(plan.is_uncertain(at(0)));
        assert_eq!(calendar.sync(&mut plan, 0), 0, "it may still appear");
        assert_eq!(calendar.sync(&mut plan, 1), 1);
        assert_eq!(calendar.entries.len(), 1);
    }

    #[test]
    fn a_move_that_broke_off_isnt_taken_for_the_users() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        calendar.sync(&mut plan, 0);
        plan.blocks[0].span = span(12);
        let write = plan.writes(at(0)).remove(0);
        assert!(matches!(write.kind, WriteKind::Move(_)));
        plan.begin(&write, Timestamp::new(at(0))).unwrap();
        calendar.write(&write);
        plan.blocks[0].span = span(14);
        assert_eq!(calendar.sync(&mut plan, 1), 1);
        assert_eq!(calendar.entries[0].span, Some(span(14)));
        assert_eq!((plan.blocks[0].span, plan.blocks[0].pinned), (span(14), false));
    }

    #[test]
    fn what_the_user_moves_or_deletes_there_counts_here() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10), block(12)]);
        calendar.sync(&mut plan, 0);
        // Far outside of what's listed.
        calendar.entries[0].span = Some(span(24 * 40));
        calendar.entries.remove(1);
        assert_eq!(calendar.sync(&mut plan, 1), 0);
        assert_eq!((plan.blocks[0].span, plan.blocks[0].pinned), (span(24 * 40), true));
        assert_eq!(plan.blocks[1].status, BlockStatus::Skipped);
        assert_eq!(calendar.sync(&mut plan, 1), 0, "it stays deleted");

        // Unless the user wants the block back.
        plan.edit_block(plan.blocks[1].id, BlockEdit::Restore, Timestamp::new(at(1)))
            .unwrap();
        assert_eq!(calendar.sync(&mut plan, 1), 1);
        assert_eq!(calendar.entries.len(), 2);
    }

    #[test]
    fn a_missed_block_can_be_moved_there_but_one_that_is_done_cant() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(1), block(3)]);
        calendar.sync(&mut plan, 0);
        plan.blocks[0].status = BlockStatus::Missed;
        plan.blocks[1].status = BlockStatus::Done;
        calendar.entries[0].span = Some(span(30));
        calendar.entries[1].span = Some(span(32));
        assert_eq!(calendar.sync(&mut plan, 5), 0);
        assert_eq!(
            (plan.blocks[0].span, plan.blocks[0].status),
            (span(30), BlockStatus::Planned)
        );
        assert_eq!(
            (plan.blocks[1].span, plan.blocks[1].status),
            (span(3), BlockStatus::Done)
        );
    }

    #[test]
    fn a_block_that_goes_out_is_marked_and_can_return() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        calendar.sync(&mut plan, 0);
        plan.blocks[0].status = BlockStatus::Removed;
        assert_eq!(calendar.sync(&mut plan, 1), 1);
        assert!(calendar.entries[0].retired);
        assert_eq!(calendar.sync(&mut plan, 1), 0);
        plan.blocks[0].status = BlockStatus::Planned;
        assert_eq!(calendar.sync(&mut plan, 1), 1);
        assert!(!calendar.entries[0].retired);
        assert_eq!(calendar.entries.len(), 1);
    }

    #[test]
    fn a_leftover_is_deleted_and_the_block_can_still_return() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10), block(12)]);
        calendar.sync(&mut plan, 0);
        assert!(plan.leftovers().is_empty());
        plan.blocks[0].status = BlockStatus::Removed;
        assert!(plan.leftovers().is_empty(), "it's marked before anything else");
        calendar.sync(&mut plan, 1);
        let leftover = plan.leftovers().remove(0);
        assert_eq!((leftover.block.id, leftover.removal), (plan.blocks[0].id, None));

        // Google asks, and the user says no: it stays, to be cleaned up later.
        plan.cleared(&leftover, Some(Removal::Asks));
        assert_eq!(plan.leftovers()[0].removal, Some(Removal::Asks));
        plan.cleared(&leftover, Some(Removal::Kept));
        assert_eq!(calendar.sync(&mut plan, 1), 0);
        assert_eq!(plan.leftovers()[0].removal, Some(Removal::Kept));

        calendar.entries.retain(|entry| entry.id != leftover.entry);
        plan.cleared(&leftover, None);
        assert!(plan.leftovers().is_empty());
        assert_eq!(calendar.sync(&mut plan, 1), 0);

        plan.blocks[0].status = BlockStatus::Planned;
        assert_eq!(calendar.sync(&mut plan, 1), 1, "it's made again");
        plan.cleared(&leftover, None);
        assert_eq!(plan.in_calendar().len(), 2, "an answer that comes late changes nothing");
    }

    #[test]
    fn a_leftover_that_the_user_deletes_by_hand_isnt_one_any_more() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        calendar.sync(&mut plan, 0);
        plan.blocks[0].status = BlockStatus::Skipped;
        calendar.sync(&mut plan, 1);
        calendar.entries.clear();
        // Also once its time has passed.
        calendar.sync(&mut plan, 30);
        assert!(plan.leftovers().is_empty());
    }

    #[test]
    fn only_an_event_that_friday_made_is_ever_a_leftover() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        calendar.sync(&mut plan, 0);
        // The user copies it, note and all, and deletes the first. Then copying starts anew.
        calendar.entries[0].id = "theirs".into();
        plan.stop_copying();
        plan.copy_to("friday".into());
        calendar.sync(&mut plan, 1);
        assert_eq!(calendar.entries.len(), 1);
        plan.blocks[0].status = BlockStatus::Removed;
        calendar.sync(&mut plan, 1);
        assert!(calendar.entries[0].retired);
        assert!(plan.leftovers().is_empty());
    }

    #[test]
    fn turning_it_off_and_on_again_finds_what_is_there() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10), block(12)]);
        calendar.sync(&mut plan, 0);
        plan.stop_copying();
        plan.blocks[0].span = span(11);
        plan.blocks[1].status = BlockStatus::Skipped;
        assert_eq!(calendar.sync(&mut plan, 0), 0);
        plan.copy_to("friday".into());
        assert_eq!(calendar.sync(&mut plan, 1), 2);
        assert_eq!(calendar.entries.len(), 2);
        assert_eq!(calendar.entries[0].span, Some(span(11)));
        assert!(calendar.entries[1].retired);
    }

    #[test]
    fn whole_days_and_the_users_own_copies_are_left_alone() {
        let mut calendar = Calendar::default();
        let mut plan = plan(vec![block(10)]);
        calendar.sync(&mut plan, 0);
        let mut twin = calendar.entries[0].clone();
        twin.id = "twin".into();
        twin.span = Some(span(12));
        calendar.entries.push(twin);
        calendar.entries[0].span = None;
        assert_eq!(calendar.sync(&mut plan, 1), 0);
        assert_eq!(plan.blocks[0].span, span(10));
    }

    #[test]
    fn a_change_made_meanwhile_stops_the_write() {
        let mut plan = plan(vec![block(10)]);
        let write = plan.writes(at(0)).remove(0);
        plan.blocks[0].status = BlockStatus::Skipped;
        assert!(plan.begin(&write, Timestamp::new(at(0))).is_err());
        plan.stop_copying();
        assert!(plan.begin(&write, Timestamp::new(at(0))).is_err());
    }

    #[test]
    fn only_a_known_block_makes_an_event_fridays() {
        let plan = plan(vec![block(10)]);
        let known = copy_note(plan.blocks[0].id);
        assert!(plan.is_own_copy("x", &known));
        assert!(
            !plan.is_own_copy("x", &copy_note(BlockId::new())),
            "someone made that up"
        );
        for text in ["", "friday-block-", "friday-block-é", "friday-block-1234"] {
            assert!(!plan.is_own_copy("x", text));
        }
        assert!(is_retired_title(&retired_title("Study")));
    }
}
