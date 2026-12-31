//! Puts work into free time. The same input always gives the same plan, and the time is part of
//! the input, so any plan can be explained and tested.
//!
//! Work with the earliest deadline goes first. When not everything fits, less important work
//! gives way, and the plan says how much is missing. When everything does, it's spread out: the
//! lightest daily load that still fits is used, so that nothing piles up at the start. A day has room
//! for one long block at least, so that short work isn't cut up.

use chrono::{DateTime, TimeDelta, Utc};

use super::free_time::FreeDay;
use super::preferences::Preferences;
use crate::schedule::TimeSpan;
use crate::work::{Priority, TaskId};

/// Blocks begin at 09:05, not at 09:03.
const GRID: i64 = 5;
/// How finely the lightest daily load is looked for, in minutes.
const LOAD_STEP: usize = 15;

/// Time to find for one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub task: TaskId,
    /// Still to be planned.
    pub minutes: u32,
    pub priority: Priority,
    /// Every block ends by then.
    pub deadline: Option<DateTime<Utc>>,
}

/// One stretch of work on a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub task: TaskId,
    pub span: TimeSpan,
}

/// Time that couldn't be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortage {
    pub task: TaskId,
    pub minutes: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Placement {
    /// In order.
    pub blocks: Vec<Placed>,
    pub short: Vec<Shortage>,
}

/// Finds time for `work` in `days`.
pub fn place(days: &[FreeDay], work: &[Work], preferences: &Preferences) -> Placement {
    let most = preferences.daily_limit;
    let mut accepted: Vec<Work> = Vec::new();
    let mut short = Vec::new();
    let mut important: Vec<_> = work.iter().filter(|work| work.minutes > 0).collect();
    important.sort_by_key(|work| (work.priority, soonest(work)));
    for work in important {
        let fits = |minutes: u32| {
            let mut all = accepted.clone();
            all.push(Work {
                minutes,
                ..work.clone()
            });
            fill(days, &all, preferences, most, false).is_some()
        };
        let minutes = match fits(work.minutes) {
            true => work.minutes,
            false => most_that(work.minutes, fits),
        };
        if minutes > 0 {
            accepted.push(Work {
                minutes,
                ..work.clone()
            });
        }
        if minutes < work.minutes {
            short.push(Shortage {
                task: work.task,
                minutes: work.minutes - minutes,
            });
        }
    }
    let lighter = (preferences.longest_block..most).step_by(LOAD_STEP);
    let blocks = lighter.chain([most]).find_map(|load| {
        let fill = |whole| fill(days, &accepted, preferences, load, whole);
        fill(true).or_else(|| fill(false))
    });
    Placement {
        blocks: blocks.unwrap_or_default(),
        short,
    }
}

fn soonest(work: &Work) -> DateTime<Utc> {
    work.deadline.unwrap_or(DateTime::<Utc>::MAX_UTC)
}

/// The most of `minutes` for which `fits` is true, in steps of the grid.
fn most_that(minutes: u32, fits: impl Fn(u32) -> bool) -> u32 {
    let grid = GRID as u32;
    let (mut good, mut bad) = (0, minutes.div_ceil(grid));
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if fits(middle * grid) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    good * grid
}

/// Places all of it, with at most `load` minutes in a day, or gives up. With `whole`, what fits in
/// one block isn't cut to fill up a day: it waits for the next.
fn fill(days: &[FreeDay], work: &[Work], preferences: &Preferences, load: u32, whole: bool) -> Option<Vec<Placed>> {
    let mut left: Vec<Work> = work.to_vec();
    left.sort_by_key(|work| (soonest(work), work.priority));
    let mut blocks = Vec::new();
    for day in days {
        let mut room = load.saturating_sub(day.planned);
        for free in &day.free {
            let mut at = on_grid(free.start());
            while let Some((work, length)) = left
                .iter_mut()
                .filter(|work| !whole || work.minutes <= room || work.minutes > preferences.longest_block)
                .find_map(|work| next_block(work, at, free.end(), room, preferences).map(|length| (work, length)))
            {
                let end = at + TimeDelta::minutes(i64::from(length));
                blocks.push(Placed {
                    task: work.task,
                    span: TimeSpan::new(at, end).ok()?,
                });
                work.minutes -= length;
                room -= length;
                at = on_grid(end + preferences.pause());
            }
        }
    }
    left.iter().all(|work| work.minutes == 0).then_some(blocks)
}

/// How long a block of this work could be, if it began at `at`.
fn next_block(
    work: &Work,
    at: DateTime<Utc>,
    free_until: DateTime<Utc>,
    room: u32,
    preferences: &Preferences,
) -> Option<u32> {
    let until = free_until.min(soonest(work));
    let time = u32::try_from((until - at).num_minutes()).unwrap_or(0);
    let left = work.minutes;
    let longest = left.min(preferences.longest_block).min(time).min(room);
    let shortest = preferences.shortest_block;
    if longest == 0 || (longest < shortest && longest < left) {
        return None;
    }
    let rest = left - longest;
    // Rather 70 and 30 minutes than 90 and 10.
    if rest > 0 && rest < shortest && left >= 2 * shortest {
        return Some(left - shortest);
    }
    Some(longest)
}

/// The next moment at which a block can begin.
pub(super) fn on_grid(at: DateTime<Utc>) -> DateTime<Utc> {
    let past = at.timestamp().rem_euclid(GRID * 60);
    if past == 0 {
        at
    } else {
        at + TimeDelta::seconds(GRID * 60 - past)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::{NaiveDate, TimeZone};
    use proptest::prelude::*;

    use super::*;

    /// January 2027, UTC. The 11th is a Monday.
    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2027, 1, day, hour, minute, 0).unwrap()
    }

    fn free(day: u32, spans: &[(u32, u32, u32, u32)]) -> FreeDay {
        let span = |&(h1, m1, h2, m2)| TimeSpan::new(at(day, h1, m1), at(day, h2, m2)).unwrap();
        FreeDay {
            date: NaiveDate::from_ymd_opt(2027, 1, day).unwrap(),
            free: spans.iter().map(span).collect(),
            planned: 0,
        }
    }

    fn preferences(daily_limit: u32) -> Preferences {
        Preferences::new("16:00-22:00", &BTreeMap::new(), [90, 30, 15, daily_limit], 24).unwrap()
    }

    fn work(minutes: u32, priority: Priority, deadline: DateTime<Utc>) -> Work {
        Work {
            task: TaskId::new(),
            minutes,
            priority,
            deadline: Some(deadline),
        }
    }

    /// The week in docs/architecture.md: an exam on Thursday, with an essay due on Friday.
    fn exam_week() -> (Vec<FreeDay>, [Work; 3]) {
        let days = vec![
            free(11, &[(16, 0, 17, 0), (18, 30, 22, 0)]),
            free(12, &[(16, 0, 22, 0)]),
            free(13, &[(16, 0, 18, 0), (20, 0, 22, 0)]),
            free(14, &[(16, 0, 22, 0)]),
        ];
        let review = work(180, Priority::HIGH, at(13, 10, 0));
        let practice = work(120, Priority::HIGH, at(13, 10, 0));
        let essay = work(120, Priority::NORMAL, at(15, 0, 0));
        (days, [review, practice, essay])
    }

    #[test]
    fn short_work_waits_for_a_day_that_takes_it_whole() {
        let days = [free(11, &[(16, 0, 22, 0)]), free(12, &[(16, 0, 22, 0)])];
        let deadline = at(14, 0, 0);
        let two = [work(60, Priority::HIGH, deadline), work(60, Priority::HIGH, deadline)];
        let lengths = |days: &[FreeDay]| -> Vec<i64> {
            let placed = place(days, &two, &preferences(180));
            assert!(placed.short.is_empty());
            placed
                .blocks
                .iter()
                .map(|block| block.span.length().num_minutes())
                .collect()
        };
        assert_eq!(lengths(&days), [60, 60]);
        assert_eq!(lengths(&days[..1]), [60, 60], "or for more work in a day");
        // Unless there's no other way.
        let gaps = [free(11, &[(16, 0, 17, 0), (18, 0, 18, 30), (20, 0, 20, 30)])];
        assert_eq!(lengths(&gaps), [60, 30, 30]);
    }

    #[test]
    fn work_is_spread_over_the_days_before_its_deadline() {
        let (days, [review, practice, essay]) = exam_week();
        let plan = place(
            &days,
            &[essay.clone(), review.clone(), practice.clone()],
            &preferences(180),
        );
        let shown: Vec<_> = plan
            .blocks
            .iter()
            .map(|block| {
                let time = |at: DateTime<Utc>| at.format("%d %H:%M").to_string();
                (block.task, time(block.span.start()), block.span.length().num_minutes())
            })
            .collect();
        let expected = [
            (review.task, "11 16:00", 60),
            (review.task, "11 18:30", 90),
            (review.task, "12 16:00", 30),
            (practice.task, "12 16:45", 90),
            (practice.task, "12 18:30", 30),
            (essay.task, "13 16:00", 90),
            (essay.task, "13 20:00", 30),
        ];
        let expected: Vec<_> = expected
            .map(|(task, at, minutes)| (task, at.to_string(), minutes))
            .into();
        assert_eq!(shown, expected);
        assert_eq!(plan.short, []);
    }

    #[test]
    fn what_does_not_fit_is_said_and_the_rest_is_planned() {
        let (days, [review, practice, essay]) = exam_week();
        let plan = place(&days, &[review, practice.clone(), essay], &preferences(120));
        let missing = Shortage {
            task: practice.task,
            minutes: 60,
        };
        assert_eq!(plan.short, [missing]);
        let planned: i64 = plan.blocks.iter().map(|block| block.span.length().num_minutes()).sum();
        assert_eq!(planned, 180 + 60 + 120);
    }

    #[test]
    fn less_important_work_gives_way_even_if_it_is_due_first() {
        let days = [free(11, &[(16, 0, 18, 0)])];
        let errand = work(60, Priority::LOW, at(11, 17, 0));
        let exam = work(105, Priority::HIGH, at(11, 18, 0));
        let plan = place(&days, &[errand.clone(), exam.clone()], &preferences(180));
        assert!(plan.short.iter().all(|short| short.task == errand.task), "{plan:?}");
        assert_eq!(plan.short.len(), 1);
    }

    #[test]
    fn blocks_are_neither_crumbs_nor_marathons() {
        let days = [free(11, &[(16, 3, 22, 0)])];
        let long = work(100, Priority::NORMAL, at(12, 0, 0));
        let lengths = |plan: Placement| -> Vec<_> {
            plan.blocks
                .iter()
                .map(|block| block.span.length().num_minutes())
                .collect()
        };
        let plan = place(&days, &[long], &preferences(180));
        assert_eq!(plan.blocks[0].span.start(), at(11, 16, 5));
        assert_eq!(lengths(plan), [70, 30]);
        // A short task is a short block.
        let call = work(10, Priority::NORMAL, at(12, 0, 0));
        assert_eq!(lengths(place(&days, &[call], &preferences(180))), [10]);
    }

    #[test]
    fn what_is_planned_already_counts_for_the_day() {
        let day = FreeDay {
            planned: 150,
            ..free(11, &[(16, 0, 22, 0)])
        };
        let plan = place(&[day], &[work(60, Priority::NORMAL, at(12, 0, 0))], &preferences(180));
        assert_eq!((plan.blocks.len(), plan.short[0].minutes), (1, 30));
    }

    proptest! {
        /// Whatever the days and the work are like, a plan keeps its promises.
        #[test]
        fn plans_keep_their_promises(
            gaps in prop::collection::vec((0u32..90, 1u32..240, 0u32..90, 1u32..200), 1..8),
            tasks in prop::collection::vec((1u32..400, 1u8..=3, prop::option::of(0i64..200)), 0..10),
            daily in 30u32..300,
        ) {
            let days: Vec<_> = gaps.iter().zip(11..).map(|(&(gap, long, pause, more), day)| {
                let first = at(day, 9, 0) + TimeDelta::minutes(gap.into());
                let middle = first + TimeDelta::minutes(long.into());
                let second = middle + TimeDelta::minutes(i64::from(pause) + 1);
                let spans = [(first, middle), (second, second + TimeDelta::minutes(more.into()))];
                FreeDay {
                    free: spans.iter().map(|&(start, end)| TimeSpan::new(start, end).unwrap()).collect(),
                    ..free(day, &[])
                }
            }).collect();
            let work: Vec<_> = tasks.iter().map(|&(minutes, priority, hours)| Work {
                task: TaskId::new(),
                minutes,
                priority: Priority::new(priority).unwrap(),
                deadline: hours.map(|hours| at(11, 0, 0) + TimeDelta::hours(hours)),
            }).collect();
            let preferences = preferences(daily);
            let plan = place(&days, &work, &preferences);
            prop_assert_eq!(&plan, &place(&days, &work, &preferences), "the same every time");

            for day in &days {
                let today: i64 = plan.blocks.iter()
                    .filter(|block| block.span.start().date_naive() == day.date)
                    .map(|block| block.span.length().num_minutes())
                    .sum();
                prop_assert!(today <= i64::from(daily), "more than the daily limit");
            }
            for pair in plan.blocks.windows(2) {
                prop_assert!(pair[0].span.end() <= pair[1].span.start(), "blocks overlap");
            }
            for block in &plan.blocks {
                let inside = |free: &TimeSpan| free.start() <= block.span.start() && block.span.end() <= free.end();
                prop_assert!(days.iter().flat_map(|day| &day.free).any(inside), "outside free time");
                let of = work.iter().find(|work| work.task == block.task).unwrap();
                prop_assert!(of.deadline.is_none_or(|deadline| block.span.end() <= deadline), "after the deadline");
                prop_assert!(block.span.length().num_minutes() <= 90, "too long");
            }
            for work in &work {
                let placed: i64 = plan.blocks.iter()
                    .filter(|block| block.task == work.task)
                    .map(|block| block.span.length().num_minutes())
                    .sum();
                let short: u32 = plan.short.iter().filter(|short| short.task == work.task).map(|short| short.minutes).sum();
                prop_assert_eq!(placed + i64::from(short), i64::from(work.minutes), "time went missing");
            }
        }
    }
}
