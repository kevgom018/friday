//! Works out a plan from how things are now. What's planned already stays unless something is in
//! its way: a plan that jumps around is one nobody follows.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Days, NaiveTime, TimeDelta, TimeZone, Utc};

use super::clock::{Pick, day_of, instant};
use super::free_time::{Commitments, FreeDay, free_days};
use super::plan::{Block, BlockChange, BlockId, BlockStatus, Later, Limits, Proposal, after, when};
use super::preferences::Preferences;
use super::scheduler::{Placed, Placement, Shortage, Work, on_grid, place};
use super::suggest::Suggestion;
use crate::schedule::{Availability, CalendarEvent, EventId, Routine, RoutineId, TimeSpan};
use crate::work::{DueDate, Priority, Task, TaskId, TaskStatus};

/// How far ahead events matter, in days. Accounts are copied about as far.
const LOOK_AHEAD: i64 = 182;
/// Preparing never begins more than this many weeks before a deadline.
const MOST_WEEKS: i64 = 8;
/// Work without a deadline goes into the next days only, in what's left.
const UNDATED_DAYS: i64 = 14;
/// How long a proposal that nobody answers stays as it is after its first block should have begun.
/// Approving it checks everything again anyway.
const UNANSWERED: TimeDelta = TimeDelta::hours(3);
/// Preparing begins early enough to need no more than this share of the free time.
const COMFORTABLE_PERCENT: u32 = 70;

/// A task that needs time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Todo {
    pub task: TaskId,
    /// All of it, what's done included.
    pub minutes: u32,
    pub priority: Priority,
    pub due: Option<DueDate>,
}

impl Todo {
    /// `None` for one that shouldn't be planned: closed, paused, handed in, gone, or without an
    /// estimate.
    pub fn of(task: &Task) -> Option<Self> {
        let open = matches!(task.status, TaskStatus::Todo | TaskStatus::InProgress);
        if !open || task.details.submitted || task.details.gone {
            return None;
        }
        Some(Self {
            task: task.id,
            minutes: task.estimate?.minutes(),
            priority: task.priority,
            due: task.due,
        })
    }
}

/// Something that a block would be on top of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clash {
    Event(EventId),
    Routine(RoutineId),
    /// Another block, of this task.
    Block(TaskId),
}

/// Everything a plan depends on.
#[derive(Debug, Clone, Copy)]
pub struct Situation<'a> {
    pub now: DateTime<Utc>,
    pub preferences: &'a Preferences,
    pub events: &'a [CalendarEvent],
    pub routines: &'a [Routine],
    /// What the suggestions would add included.
    pub todo: &'a [Todo],
    pub suggestions: &'a [Suggestion],
    pub blocks: &'a [Block],
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub suggestions: Vec<Suggestion>,
    pub changes: Vec<BlockChange>,
    pub short: Vec<Shortage>,
    pub later: Vec<Later>,
    pub overdue: Vec<TaskId>,
    /// Why there should be a plan, one line each: work without a time, and blocks that something
    /// got in the way of. The same reasons give the same lines on another day.
    pub needs: BTreeSet<String>,
}

impl Situation<'_> {
    /// How far ahead to look.
    pub fn window(now: DateTime<Utc>) -> TimeSpan {
        TimeSpan::new(now, now + TimeDelta::days(LOOK_AHEAD)).expect("it's in the future")
    }

    /// When a task has to be finished.
    fn due<Z: TimeZone>(&self, zone: &Z, todo: &Todo) -> Option<DateTime<Utc>> {
        Some(match todo.due? {
            // Until the end of that day.
            DueDate::Day(day) => {
                let after = day.checked_add_days(Days::new(1)).unwrap_or(day);
                instant(zone, after.and_time(NaiveTime::MIN), Pick::First)
            }
            DueDate::Time(time) => instant(zone, time, Pick::First),
        })
    }

    /// When Friday plans to be finished. Once that has passed, the real deadline counts.
    fn goal<Z: TimeZone>(&self, zone: &Z, todo: &Todo) -> Option<DateTime<Utc>> {
        let due = self.due(zone, todo)?;
        let early = due - self.preferences.buffer();
        Some(if early > self.now { early } else { due })
    }

    /// Time the user said they don't want to work in, by skipping a block there.
    fn unwanted(&self) -> Vec<TimeSpan> {
        let skipped = self.blocks.iter().filter(|block| block.status == BlockStatus::Skipped);
        skipped.map(|block| block.span).collect()
    }

    fn free<Z: TimeZone>(&self, zone: &Z, blocks: &[TimeSpan], window: TimeSpan) -> Vec<FreeDay> {
        let unwanted = self.unwanted();
        let commitments = Commitments {
            events: self.events,
            routines: self.routines,
            blocks,
            unwanted: &unwanted,
        };
        free_days(zone, self.preferences, commitments, window)
    }

    /// Whether a busy event or a routine is at that time.
    fn in_the_way<Z: TimeZone>(&self, zone: &Z, span: TimeSpan) -> bool {
        let fixed = Commitments {
            events: self.events,
            routines: self.routines,
            ..Default::default()
        };
        !fixed.taken(zone, span).is_empty()
    }

    /// What's at that time already, apart from this block.
    pub fn clashes<Z: TimeZone>(&self, zone: &Z, block: Option<BlockId>, span: TimeSpan) -> Vec<Clash> {
        let events = self
            .events
            .iter()
            .filter(|event| event.availability() == Availability::Busy && event.span.overlaps(span))
            .map(|event| Clash::Event(event.id));
        let routines = self.routines.iter().filter(|routine| {
            let only = Commitments {
                routines: std::slice::from_ref(routine),
                ..Default::default()
            };
            !only.taken(zone, span).is_empty()
        });
        let blocks = self.blocks.iter().filter(|other| {
            Some(other.id) != block && other.status == BlockStatus::Planned && other.span.overlaps(span)
        });
        events
            .chain(routines.map(|routine| Clash::Routine(routine.id)))
            .chain(blocks.map(|other| Clash::Block(other.task)))
            .collect()
    }

    /// Whether a block could be at that time: nothing else is there, and it isn't over.
    pub fn is_free<Z: TimeZone>(&self, zone: &Z, block: BlockId, span: TimeSpan) -> bool {
        span.end() > self.now && self.clashes(zone, Some(block), span).is_empty()
    }

    /// Whether a task's deadline is before this.
    pub fn is_late<Z: TimeZone>(&self, zone: &Z, task: TaskId, span: TimeSpan) -> bool {
        let todo = self.todo.iter().find(|todo| todo.task == task);
        todo.and_then(|todo| self.due(zone, todo))
            .is_some_and(|due| span.end() > due)
    }

    /// Times of that length in which work can be planned, the closest to `wanted` first.
    pub fn alternatives<Z: TimeZone>(
        &self,
        zone: &Z,
        block: Option<BlockId>,
        wanted: TimeSpan,
        most: usize,
    ) -> Vec<TimeSpan> {
        let others = self.blocks.iter().filter(|other| Some(other.id) != block);
        let blocks: Vec<_> = others
            .filter(|other| other.is_ahead(self.now))
            .map(|other| other.span)
            .collect();
        let days = self.free(zone, &blocks, Self::window(self.now));
        closest(days.iter().flat_map(|day| &day.free), wanted, most)
    }

    /// Minutes that can still be planned before a deadline, or in the weeks to come without one.
    pub fn room<Z: TimeZone>(&self, zone: &Z, due: Option<DueDate>) -> u32 {
        let ahead = self.blocks.iter().filter(|block| block.is_ahead(self.now));
        let blocks: Vec<_> = ahead.map(|block| block.span).collect();
        let day = |at| day_of(zone, at);
        let last = due.map_or_else(|| day(self.now + TimeDelta::days(UNDATED_DAYS)), DueDate::day);
        let days = self.free(zone, &blocks, Self::window(self.now));
        let before = days.iter().filter(|free| free.date < last);
        before.map(|free| free.room(self.preferences)).sum()
    }

    /// Whether every change can still be made as it says: the user approves what they saw, or
    /// nothing.
    pub fn holds<Z: TimeZone>(&self, zone: &Z, proposal: &Proposal) -> bool {
        let changed: BTreeSet<_> = proposal.changes.iter().map(BlockChange::block).collect();
        let staying = self
            .blocks
            .iter()
            .filter(|block| block.is_ahead(self.now) && !changed.contains(&block.id));
        let mut there: Vec<_> = staying.map(|block| block.span).collect();
        proposal.changes.iter().all(|change| {
            let as_it_was = change.old_span().is_none_or(|old| {
                self.blocks.iter().any(|block| {
                    block.id == change.block() && block.status == BlockStatus::Planned && block.span == old
                })
            });
            let Some(span) = change.new_span() else {
                return as_it_was;
            };
            let todo = self.todo.iter().find(|todo| todo.task == change.task());
            let in_time = todo.is_some_and(|todo| self.due(zone, todo).is_none_or(|due| span.end() <= due));
            let free = !self.in_the_way(zone, span) && !there.iter().any(|other| other.overlaps(span));
            there.push(span);
            as_it_was && in_time && free && span.start() >= self.now
        })
    }

    /// Whether an open proposal is still what Friday would say: its times are free, and it's about
    /// the same work.
    pub fn is_current<Z: TimeZone>(&self, zone: &Z, proposal: &Proposal) -> bool {
        let mut times = proposal.changes.iter().filter_map(BlockChange::new_span);
        let has_begun = times.any(|span| span.start() < self.now);
        let is_recent = self.now < proposal.created_at.instant() + UNANSWERED;
        let still_good = self.holds(zone, proposal) || (has_begun && is_recent);
        still_good && self.draft(zone).needs == proposal.needs
    }

    /// The plan that Friday would make now.
    pub fn draft<Z: TimeZone>(&self, zone: &Z) -> Draft {
        let mut draft = Draft {
            suggestions: self.suggestions.to_vec(),
            ..Default::default()
        };
        let ahead: Vec<Block> = self
            .blocks
            .iter()
            .filter(|block| block.is_ahead(self.now))
            .copied()
            .collect();
        let mut kept: Vec<Block> = Vec::new();
        for block in &ahead {
            let todo = self.todo.iter().find(|todo| todo.task == block.task);
            let in_time = todo.is_some_and(|todo| self.due(zone, todo).is_none_or(|due| block.span.end() <= due));
            let begun = block.span.start() <= self.now;
            if begun || (in_time && !self.in_the_way(zone, block.span)) {
                kept.push(*block);
            } else {
                draft.needs.insert(format!("block {}", block.id));
            }
        }
        for todo in self.todo {
            self.trim(todo, &mut kept, &mut draft.needs);
        }

        let window = Self::window(self.now);
        let spans = |blocks: &[Block]| blocks.iter().map(|block| block.span).collect::<Vec<_>>();
        let days = self.free(zone, &spans(&kept), window);
        let mut dated = Vec::new();
        let mut undated = Vec::new();
        for todo in self.todo {
            let work = Work {
                task: todo.task,
                minutes: self.left(todo, &kept),
                priority: todo.priority,
                deadline: self.goal(zone, todo),
            };
            if work.minutes == 0 {
                continue;
            }
            match work.deadline {
                Some(deadline) if deadline <= self.now => draft.overdue.push(work.task),
                Some(_) => dated.push(work),
                None => undated.push(work),
            }
        }
        // Once preparing has begun it goes on, however little is left.
        let has_begun = |task| {
            let mut blocks = self.blocks.iter();
            blocks.any(|block| block.task == task && block.status != BlockStatus::Removed)
        };
        let far: Vec<_> = dated
            .iter()
            .filter(|work| !has_begun(work.task))
            .filter_map(|work| {
                let from = self.begins(zone, &days, &dated, work.deadline?);
                (from > self.now).then(|| Later {
                    task: work.task,
                    from: day_of(zone, from),
                })
            })
            .collect();
        dated.retain(|work| far.iter().all(|later| later.task != work.task));
        draft.later = far;
        for work in dated.iter().chain(&undated) {
            // The real deadline: Friday's own can change from one day to the next.
            let todo = self.todo.iter().find(|todo| todo.task == work.task);
            let due = todo.and_then(|todo| todo.due).map(|due| due.to_string());
            let due = due.unwrap_or_else(|| "none".into());
            draft.needs.insert(format!("task {} {} {due}", work.task, work.minutes));
        }

        let mut placement = place(&days, &dated, self.preferences);
        // When there isn't enough room around the blocks that are there, moving them may help.
        if !placement.short.is_empty() {
            let (fixed, loose): (Vec<Block>, Vec<Block>) = kept
                .iter()
                .partition(|block| block.pinned || block.span.start() <= self.now);
            let (mut all, mut rest) = (dated.clone(), undated.clone());
            for block in &loose {
                let Some(todo) = self.todo.iter().find(|todo| todo.task == block.task) else {
                    continue;
                };
                let deadline = self.goal(zone, todo);
                let list = if deadline.is_some() { &mut all } else { &mut rest };
                match list.iter_mut().find(|work| work.task == block.task) {
                    Some(work) => work.minutes += minutes(block.span),
                    None => list.push(Work {
                        task: todo.task,
                        minutes: minutes(block.span),
                        priority: todo.priority,
                        deadline,
                    }),
                }
            }
            let days = self.free(zone, &spans(&fixed), window);
            let again = place(&days, &all, self.preferences);
            if self.weight(&again) < self.weight(&placement) {
                placement = again;
                undated = rest;
                kept = fixed;
            }
        }
        draft.short = placement.short;
        let mut placed = placement.blocks;

        // What has no deadline takes what's left.
        let mut there = spans(&kept);
        there.extend(placed.iter().map(|block| block.span));
        let soon = TimeSpan::new(self.now, self.now + TimeDelta::days(UNDATED_DAYS)).expect("it's in the future");
        placed.extend(place(&self.free(zone, &there, soon), &undated, self.preferences).blocks);
        let gone: Vec<_> = ahead.iter().filter(|block| !kept.contains(block)).copied().collect();
        draft.changes = changes(gone, placed);
        draft
    }

    /// Works a proposal out again after the user changed a suggestion in it. The times that they
    /// picked in it stay.
    pub fn redraft<Z: TimeZone>(&self, zone: &Z, proposed: &[BlockChange]) -> Draft {
        let picked = proposed.iter().filter(|change| {
            let known = self.todo.iter().any(|todo| todo.task == change.task());
            let pinned = matches!(
                change,
                BlockChange::Add { pinned: true, .. } | BlockChange::Move { pinned: true, .. }
            );
            known && pinned
        });
        let picked: Vec<_> = picked.copied().collect();
        let blocks = after(self.blocks, &picked);
        let with_picked = Situation {
            blocks: &blocks,
            ..*self
        };
        let mut draft = with_picked.draft(zone);
        draft.changes = between(self.blocks, &after(&blocks, &draft.changes));
        // As a plan that's made from nothing would say it, or a declined one would come back.
        draft.needs = self.draft(zone).needs;
        draft
    }

    /// Takes out the last blocks of a task that needs less time than it has.
    fn trim(&self, todo: &Todo, kept: &mut Vec<Block>, needs: &mut BTreeSet<String>) {
        loop {
            let planned: u32 = kept
                .iter()
                .filter(|block| block.task == todo.task)
                .map(|block| minutes(block.span))
                .sum();
            let extra = (self.finished(todo) + planned).saturating_sub(todo.minutes);
            let last = kept
                .iter()
                .enumerate()
                .filter(|(_, block)| block.task == todo.task && !block.pinned && block.span.start() > self.now)
                .filter(|(_, block)| minutes(block.span) <= extra)
                .max_by_key(|(_, block)| block.span.start())
                .map(|(index, _)| index);
            let Some(last) = last else { return };
            needs.insert(format!("block {}", kept.remove(last).id));
        }
    }

    fn finished(&self, todo: &Todo) -> u32 {
        let of_task = self.blocks.iter().filter(|block| block.task == todo.task);
        of_task
            .filter(|block| match block.status {
                BlockStatus::Done | BlockStatus::Dropped => true,
                // It has just ended. Until it's missed, it's for the user to say.
                BlockStatus::Planned => block.span.end() <= self.now,
                _ => false,
            })
            .map(|block| minutes(block.span))
            .sum()
    }

    /// Minutes that still need a time.
    fn left(&self, todo: &Todo, kept: &[Block]) -> u32 {
        let planned = kept.iter().filter(|block| block.task == todo.task);
        let planned: u32 = planned.map(|block| minutes(block.span)).sum();
        todo.minutes.saturating_sub(self.finished(todo) + planned)
    }

    /// How bad the shortages are: what's important counts first.
    fn weight(&self, placement: &Placement) -> BTreeMap<Priority, u32> {
        let mut weight: BTreeMap<_, u32> = [Priority::HIGH, Priority::NORMAL, Priority::LOW]
            .map(|priority| (priority, 0))
            .into();
        for short in &placement.short {
            let todo = self.todo.iter().find(|todo| todo.task == short.task);
            *weight
                .entry(todo.map_or(Priority::NORMAL, |todo| todo.priority))
                .or_default() += short.minutes;
        }
        weight
    }

    /// When to begin working toward a deadline: one week before it, or two, or more, depending on
    /// how much there is to do by then and how full those weeks are.
    fn begins<Z: TimeZone>(&self, zone: &Z, days: &[FreeDay], all: &[Work], deadline: DateTime<Utc>) -> DateTime<Utc> {
        let mut from = deadline;
        for weeks in 1..=MOST_WEEKS {
            from = deadline - TimeDelta::weeks(weeks);
            if from <= self.now {
                break;
            }
            let due_then = all
                .iter()
                .filter(|work| work.deadline.is_some_and(|other| other > from && other <= deadline));
            let needed: u32 = due_then.map(|work| work.minutes).sum();
            let (first, last) = (day_of(zone, from), day_of(zone, deadline));
            let room: u32 = days
                .iter()
                .filter(|day| day.date >= first && day.date < last)
                .map(|day| day.room(self.preferences))
                .sum();
            if needed * 100 <= room * COMFORTABLE_PERCENT {
                break;
            }
        }
        from
    }

    /// What the user could allow so that everything fits. Each one was tried.
    pub fn ways_out<Z: TimeZone>(&self, zone: &Z) -> Vec<Limits> {
        let usual = self.preferences;
        let works = |limits: Limits| {
            let preferences = usual.with(limits);
            let situation = Situation {
                preferences: &preferences,
                ..*self
            };
            situation.draft(zone).short.is_empty()
        };
        let longer = |buffer_hours: Option<u32>| {
            let step = 30;
            let daily = (1..=8).map(|steps| usual.daily_limit + steps * step);
            daily
                .map(|minutes| Limits {
                    daily_minutes: Some(minutes),
                    buffer_hours,
                })
                .find(|limits| works(*limits))
        };
        let closer = [12, 6, 0]
            .into_iter()
            .filter(|hours| *hours < usual.buffer_hours)
            .map(|hours| Limits {
                daily_minutes: None,
                buffer_hours: Some(hours),
            })
            .find(|limits| works(*limits));
        let ways: Vec<_> = longer(None).into_iter().chain(closer).collect();
        if ways.is_empty() && usual.buffer_hours > 0 {
            return longer(Some(0)).into_iter().collect();
        }
        ways
    }
}

fn minutes(span: TimeSpan) -> u32 {
    u32::try_from(span.length().num_minutes()).unwrap_or(0)
}

/// From the blocks that can't stay and those that should be there to what changes. A block whose
/// work only gets another time keeps its identity.
fn changes(mut gone: Vec<Block>, mut placed: Vec<Placed>) -> Vec<BlockChange> {
    let mut changes = Vec::new();
    let same = |old: &Block, new: &Placed| old.task == new.task && old.span == new.span;
    gone.retain(|old| match placed.iter().position(|new| same(old, new)) {
        Some(index) => {
            placed.remove(index);
            false
        }
        None => true,
    });
    for exact in [true, false] {
        gone.retain(|old| {
            let fits = |new: &Placed| old.task == new.task && (!exact || old.span.length() == new.span.length());
            let Some(index) = placed.iter().position(fits) else {
                return true;
            };
            changes.push(BlockChange::Move {
                block: old.id,
                task: old.task,
                from: old.span,
                to: placed.remove(index).span,
                pinned: false,
            });
            false
        });
    }
    changes.extend(gone.iter().map(|old| BlockChange::Remove {
        block: old.id,
        task: old.task,
        span: old.span,
    }));
    changes.extend(placed.iter().map(|new| BlockChange::Add {
        block: BlockId::new(),
        task: new.task,
        span: new.span,
        pinned: false,
    }));
    changes.sort_by_key(when);
    changes
}

/// The changes that lead from these blocks to those.
fn between(old: &[Block], new: &[Block]) -> Vec<BlockChange> {
    let mut changes: Vec<_> = new
        .iter()
        .filter_map(|new| match old.iter().find(|old| old.id == new.id) {
            None => (new.status == BlockStatus::Planned).then_some(BlockChange::Add {
                block: new.id,
                task: new.task,
                span: new.span,
                pinned: new.pinned,
            }),
            Some(old) if old.status != BlockStatus::Removed && new.status == BlockStatus::Removed => {
                Some(BlockChange::Remove {
                    block: old.id,
                    task: old.task,
                    span: old.span,
                })
            }
            Some(old) => (old.span != new.span).then_some(BlockChange::Move {
                block: old.id,
                task: old.task,
                from: old.span,
                to: new.span,
                pinned: new.pinned,
            }),
        })
        .collect();
    changes.sort_by_key(when);
    changes
}

/// Stretches as long as `wanted`, in `free`, the closest first.
pub(super) fn closest<'a>(free: impl Iterator<Item = &'a TimeSpan>, wanted: TimeSpan, most: usize) -> Vec<TimeSpan> {
    let length = wanted.length();
    let mut found: Vec<_> = free
        .filter_map(|free| TimeSpan::new(on_grid(free.start()), free.end()).ok())
        .filter(|free| free.length() >= length)
        .filter_map(|free| {
            let start = wanted.start().clamp(free.start(), free.end() - length);
            TimeSpan::new(start, start + length).ok()
        })
        .collect();
    found.sort_by_key(|span| (span.start() - wanted.start()).abs());
    found.truncate(most);
    found
}

#[cfg(test)]
mod tests {
    use chrono_tz::America::Puerto_Rico;

    use super::*;
    use crate::planning::{BlockEdit, Plan, ProposalEdit, ProposalStatus};
    use crate::schedule::{CalendarEventChanges, ClockTime, RoutineChanges, RoutineKind, Weekdays};
    use crate::{Timestamp, Title};

    /// January 2027 in Puerto Rico. The 11th is a Monday.
    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        let local = Puerto_Rico.with_ymd_and_hms(2027, 1, day, hour, minute, 0);
        local.unwrap().with_timezone(&Utc)
    }

    fn span(day: u32, from: u32, to: u32) -> TimeSpan {
        TimeSpan::new(at(day, from, 0), at(day, to, 0)).unwrap()
    }

    fn event(title: &str, span: TimeSpan) -> CalendarEvent {
        CalendarEvent::create(CalendarEventChanges {
            title: Some(Title::new(title).unwrap()),
            start: Some(span.start()),
            end: Some(span.end()),
            ..Default::default()
        })
        .unwrap()
    }

    fn sleep() -> Routine {
        Routine::create(RoutineChanges {
            title: Some(Title::new("Sleep").unwrap()),
            kind: Some(RoutineKind::Sleep),
            days: Some(Weekdays::new(["mon", "tue", "wed", "thu", "fri", "sat", "sun"]).unwrap()),
            start: Some(ClockTime::parse("21:00").unwrap()),
            end: Some(ClockTime::parse("07:00").unwrap()),
            ..Default::default()
        })
        .unwrap()
    }

    fn todo(minutes: u32, due: &str) -> Todo {
        Todo {
            task: TaskId::new(),
            minutes,
            priority: Priority::NORMAL,
            due: DueDate::parse(due).ok(),
        }
    }

    /// A small world in which a user makes plans and answers them.
    struct Desk {
        now: DateTime<Utc>,
        preferences: Preferences,
        events: Vec<CalendarEvent>,
        routines: Vec<Routine>,
        todo: Vec<Todo>,
        plan: Plan,
    }

    impl Desk {
        fn new(todo: Vec<Todo>) -> Self {
            Self {
                now: at(11, 8, 0),
                preferences: Preferences::new("16:00-22:00", &BTreeMap::new(), [90, 30, 15, 180], 24).unwrap(),
                events: vec![],
                routines: vec![sleep()],
                todo,
                plan: Plan::default(),
            }
        }

        fn situation(&self) -> Situation<'_> {
            Situation {
                now: self.now,
                preferences: &self.preferences,
                events: &self.events,
                routines: &self.routines,
                todo: &self.todo,
                suggestions: &[],
                blocks: self.plan.blocks(),
            }
        }

        fn draft(&self) -> Draft {
            self.situation().draft(&Puerto_Rico)
        }

        fn stamp(&self) -> Timestamp {
            Timestamp::new(self.now)
        }

        /// Proposes a plan and says yes to it.
        fn accept(&mut self) {
            let draft = self.draft();
            let id = self.plan.propose(draft, vec![], Limits::default(), self.stamp());
            assert!(self.situation().holds(&Puerto_Rico, self.plan.open().unwrap()));
            self.plan.approve(id, 1, self.stamp()).unwrap();
            let needs = self.draft().needs;
            self.plan.settle(id, needs);
        }

        fn undo(&mut self) {
            let before = self.plan.clone();
            let (preferences, events, routines, todo) = (&self.preferences, &self.events, &self.routines, &self.todo);
            let now = self.now;
            let free = |plan: &Plan, block, span| {
                let situation = Situation {
                    now,
                    preferences,
                    events,
                    routines,
                    todo,
                    suggestions: &[],
                    blocks: plan.blocks(),
                };
                situation.is_free(&Puerto_Rico, block, span)
            };
            self.plan.undo(Timestamp::new(now), free).unwrap();
            assert_ne!(self.plan, before);
        }

        fn ahead(&self) -> Vec<TimeSpan> {
            let mut ahead: Vec<_> = self
                .plan
                .blocks()
                .iter()
                .filter(|block| block.is_ahead(self.now))
                .collect();
            ahead.sort_by_key(|block| block.span.start());
            ahead.iter().map(|block| block.span).collect()
        }
    }

    #[test]
    fn nothing_changes_when_everything_has_its_time() {
        let mut desk = Desk::new(vec![todo(300, "2027-01-15"), todo(60, "")]);
        desk.accept();
        let planned: u32 = desk.ahead().iter().map(|span| minutes(*span)).sum();
        assert_eq!(planned, 360);
        let again = desk.draft();
        assert_eq!((again.changes, again.needs.is_empty()), (vec![], true));
        // Nor on the next day, if the user did what was planned.
        desk.now = at(12, 8, 0);
        let past: Vec<_> = desk
            .plan
            .blocks()
            .iter()
            .filter(|block| block.span.end() < desk.now)
            .map(|block| block.id)
            .collect();
        assert!(!past.is_empty());
        for id in past {
            desk.plan.edit_block(id, BlockEdit::Done, desk.stamp()).unwrap();
        }
        assert_eq!(desk.draft().changes, vec![]);
    }

    #[test]
    fn work_that_was_missed_gets_another_time_and_the_rest_stays() {
        let mut desk = Desk::new(vec![todo(240, "2027-01-15")]);
        desk.accept();
        let before = desk.ahead();
        desk.now = at(12, 8, 0);
        desk.plan.miss(desk.now);
        let missed: u32 = before
            .iter()
            .filter(|span| span.end() < desk.now)
            .map(|span| minutes(*span))
            .sum();
        let draft = desk.draft();
        let added: u32 = draft
            .changes
            .iter()
            .map(|change| minutes(change.new_span().unwrap()))
            .sum();
        assert_eq!(added, missed);
        assert!(
            draft
                .changes
                .iter()
                .all(|change| matches!(change, BlockChange::Add { .. })),
            "{draft:?}"
        );
        assert!(desk.plan.is_news(&draft.needs));
    }

    #[test]
    fn a_new_event_moves_only_the_block_it_is_in_the_way_of() {
        let mut desk = Desk::new(vec![todo(360, "2027-01-16")]);
        desk.accept();
        let hit = desk.plan.blocks()[0];
        desk.events.push(event("Dentist", hit.span));
        let draft = desk.draft();
        let [BlockChange::Move { block, from, to, .. }] = draft.changes[..] else {
            panic!("{draft:?}");
        };
        assert_eq!((block, from), (hit.id, hit.span));
        assert!(desk.situation().is_free(&Puerto_Rico, block, to));
        assert!(desk.plan.is_news(&draft.needs));
        desk.accept();
        assert_eq!(desk.draft().changes, vec![]);
    }

    #[test]
    fn what_the_user_changed_survives_a_new_plan() {
        let mut desk = Desk::new(vec![todo(480, "2027-01-17"), todo(60, "2027-01-14")]);
        desk.accept();
        let ids: Vec<_> = desk.plan.blocks().iter().map(|block| block.id).collect();
        let early = span(13, 10, 11);
        desk.plan
            .edit_block(ids[0], BlockEdit::Move(early), desk.stamp())
            .unwrap();
        desk.plan.edit_block(ids[1], BlockEdit::Done, desk.stamp()).unwrap();
        desk.plan.edit_block(ids[2], BlockEdit::Drop, desk.stamp()).unwrap();
        desk.plan.edit_block(ids[3], BlockEdit::Skip, desk.stamp()).unwrap();
        let skipped = desk.plan.blocks()[3].span;
        // Something big and urgent arrives, so everything that can move may have to.
        desk.todo.push(Todo {
            priority: Priority::HIGH,
            ..todo(600, "2027-01-16")
        });
        let draft = desk.draft();
        assert!(
            draft.changes.iter().all(|change| !ids[..4].contains(&change.block())),
            "{draft:?}"
        );
        let there = |span: &TimeSpan| span.overlaps(skipped) || span.overlaps(early);
        assert!(
            !draft
                .changes
                .iter()
                .filter_map(|change| change.new_span())
                .any(|span| there(&span))
        );
        desk.accept();
        assert!(desk.ahead().contains(&early));
    }

    #[test]
    fn important_work_can_push_other_work_aside() {
        let mut desk = Desk::new(vec![Todo {
            priority: Priority::LOW,
            ..todo(540, "2027-01-14T10:00")
        }]);
        desk.preferences.buffer_hours = 0;
        desk.accept();
        desk.todo.push(Todo {
            priority: Priority::HIGH,
            ..todo(300, "2027-01-14T10:00")
        });
        let draft = desk.draft();
        assert!(
            draft.short.iter().all(|short| short.task == desk.todo[0].task),
            "{draft:?}"
        );
        assert_eq!(draft.short[0].minutes, 300);
        assert!(
            draft
                .changes
                .iter()
                .any(|change| matches!(change, BlockChange::Remove { .. }))
        );
    }

    #[test]
    fn a_shortage_comes_with_ways_out_that_work() {
        // From Monday morning until Wednesday morning there are 6 hours.
        let mut desk = Desk::new(vec![todo(420, "2027-01-14T08:00")]);
        assert_eq!(desk.draft().short[0].minutes, 60);
        let ways = desk.situation().ways_out(&Puerto_Rico);
        let daily = Limits {
            daily_minutes: Some(210),
            buffer_hours: None,
        };
        let buffer = Limits {
            daily_minutes: None,
            buffer_hours: Some(12),
        };
        assert_eq!(ways, [daily, buffer]);
        for way in ways {
            desk.preferences = desk.preferences.with(way);
            assert_eq!(desk.draft().short, vec![]);
        }
        // Nothing helps when there's far too much.
        desk.todo[0].minutes = 6000;
        assert_eq!(desk.situation().ways_out(&Puerto_Rico), vec![]);
    }

    #[test]
    fn preparing_begins_earlier_the_more_there_is_to_do() {
        let begins = |minutes| {
            let mut desk = Desk::new(vec![todo(minutes, "2027-02-26")]);
            desk.preferences.buffer_hours = 0;
            let draft = desk.draft();
            assert_eq!(draft.changes, vec![]);
            assert!(draft.needs.is_empty(), "waiting is not a reason for a plan");
            draft.later[0].from.to_string()
        };
        // 3 hours a day are 21 in a week, and 70% of that is less than 15.
        assert_eq!(begins(14 * 60), "2027-02-20");
        assert_eq!(begins(15 * 60), "2027-02-13");
        assert_eq!(begins(40 * 60), "2027-02-06");
        let mut desk = Desk::new(vec![todo(14 * 60, "2027-02-26")]);
        desk.now = at(11, 8, 0) + TimeDelta::days(43);
        assert!(!desk.draft().changes.is_empty());
    }

    #[test]
    fn deadlines_that_passed_are_said() {
        let desk = Desk::new(vec![todo(60, "2027-01-10"), todo(60, "2027-01-11T20:00")]);
        let draft = desk.draft();
        assert_eq!(draft.overdue, [desk.todo[0].task]);
        // Inside the buffer, the real deadline counts.
        assert_eq!(draft.changes.len(), 1);
        assert!(draft.changes[0].new_span().unwrap().end() <= at(11, 20, 0));
    }

    #[test]
    fn only_the_version_that_was_seen_can_be_approved() {
        let mut desk = Desk::new(vec![todo(240, "2027-01-15")]);
        let draft = desk.draft();
        let id = desk.plan.propose(draft, vec![], Limits::default(), desk.stamp());
        let block = desk.plan.open().unwrap().changes[0].block();
        let moved = ProposalEdit::Move(span(12, 12, 13));
        desk.plan.edit_proposal(id, 1, block, moved).unwrap();
        assert!(
            desk.plan
                .approve(id, 1, desk.stamp())
                .unwrap_err()
                .to_string()
                .contains("changed")
        );
        assert_eq!(desk.plan.blocks(), []);
        // And only while its times are still free.
        assert!(desk.situation().holds(&Puerto_Rico, desk.plan.open().unwrap()));
        desk.events.push(event("Lunch", span(12, 12, 13)));
        assert!(!desk.situation().holds(&Puerto_Rico, desk.plan.open().unwrap()));
        desk.events.clear();
        desk.plan.approve(id, 2, desk.stamp()).unwrap();
        assert!(desk.plan.approve(id, 2, desk.stamp()).is_err());
        assert!(desk.plan.blocks().iter().any(|saved| saved.id == block && saved.pinned));
    }

    #[test]
    fn a_plan_that_was_declined_is_not_news() {
        let mut desk = Desk::new(vec![todo(240, "2027-01-15")]);
        let draft = desk.draft();
        assert!(desk.plan.is_news(&draft.needs));
        let id = desk.plan.propose(draft, vec![], Limits::default(), desk.stamp());
        assert!(!desk.plan.is_news(&desk.draft().needs), "it's on the board");
        desk.plan.decline(id, 1, desk.stamp()).unwrap();
        desk.now = at(12, 8, 0);
        assert!(!desk.plan.is_news(&desk.draft().needs));
        desk.todo[0].minutes = 300;
        assert!(desk.plan.is_news(&desk.draft().needs));
    }

    #[test]
    fn a_plan_can_be_undone_without_losing_the_users_own_changes() {
        let mut desk = Desk::new(vec![todo(240, "2027-01-15")]);
        desk.accept();
        let first = desk.ahead();
        let hit = desk.plan.blocks()[1];
        desk.events.push(event("Dentist", hit.span));
        desk.todo.push(todo(60, "2027-01-15"));
        desk.accept();
        assert_ne!(desk.ahead(), first);
        // The dentist is still there, so the block that moved for it stays where it is.
        desk.undo();
        assert_eq!(desk.ahead().len(), first.len());
        assert!(!desk.ahead().contains(&hit.span));
        let own = desk.plan.blocks()[0].id;
        desk.plan
            .edit_block(own, BlockEdit::Move(span(12, 10, 11)), desk.stamp())
            .unwrap();
        desk.undo();
        assert!(desk.ahead().contains(&span(12, 10, 11)));
        assert!(desk.plan.last_approved().is_none());
        assert!(
            desk.plan
                .proposals()
                .iter()
                .all(|it| it.status == ProposalStatus::Undone)
        );
    }

    #[test]
    fn other_times_are_the_closest_ones() {
        let mut desk = Desk::new(vec![]);
        desk.events.push(event("Dentist", span(12, 16, 18)));
        let wanted = span(12, 17, 18);
        let times = desk.situation().alternatives(&Puerto_Rico, None, wanted, 2);
        assert_eq!(times, [span(12, 18, 19), span(11, 20, 21)]);
    }
}
