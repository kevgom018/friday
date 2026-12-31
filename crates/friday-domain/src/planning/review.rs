//! Looking at the plan again without being asked: every night, when something arrives, and when a
//! block is missed (docs/decisions/0034-planning-again.md). What Friday finds is only ever a
//! proposal, and she keeps quiet about what the user has answered already.

use std::collections::BTreeSet;

use chrono::{DateTime, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};

use super::clock::{Pick, instant};
use super::plan::{BlockStatus, Plan};
use super::suggest::Target;
use crate::schedule::{CalendarEvent, EventStatus};
use crate::shared::Timestamp;
use crate::work::{Task, TaskStatus};

/// The user has this long to say that a block is done, before Friday takes it for missed.
const TIME_TO_SAY: TimeDelta = TimeDelta::hours(1);
/// When a night begins, on the user's clock. Most people are asleep, and what's due today isn't
/// yet.
const NIGHT_BEGINS: NaiveTime = NaiveTime::from_hms_opt(3, 0, 0).unwrap();
/// How often the model may be asked from one night to the next, failures included.
const MOST_CALLS: u32 = 5;
/// Exams further away than this are left for later.
const LOOK_AHEAD: TimeDelta = TimeDelta::weeks(8);

/// What Friday remembers from looking at the plan by herself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    /// The last night that she did. Nights count from 03:00.
    pub night: Option<NaiveDate>,
    pub reviewed_at: Option<Timestamp>,
    /// How often she asked the model since then.
    pub calls: u32,
    /// Why the last try didn't work out.
    pub problem: Option<String>,
    /// The exams and assignments that she looked at. She suggests something for each only once.
    pub known: BTreeSet<String>,
}

/// The night that a moment belongs to: the evening before 03:00 is still yesterday.
pub fn night_of(local: NaiveDateTime) -> NaiveDate {
    match local.time() < NIGHT_BEGINS {
        true => local.date().pred_opt().unwrap_or(local.date()),
        false => local.date(),
    }
}

/// The words for an exam, in the languages the user studies in, without accents.
const EXAMS: &[&str] = &[
    "exam",
    "exams",
    "examen",
    "examenes",
    "examination",
    "midterm",
    "midterms",
    "parcial",
    "parciales",
    "quiz",
    "quizzes",
    "quices",
    "prueba",
    "pruebas",
    "test",
    "tests",
];

/// Whether a title is about an exam. Only words count: "example" and "latest" don't.
pub fn is_exam(title: &str) -> bool {
    let plain = |c: char| match c {
        'á' => 'a',
        'é' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' => 'u',
        c => c,
    };
    // Some calendars write an accent as a character of its own, which goes with the letter.
    let accents = '\u{300}'..='\u{36f}';
    let title: String = title
        .to_lowercase()
        .chars()
        .filter(|c| !accents.contains(c))
        .map(plain)
        .collect();
    title
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| EXAMS.contains(&word))
}

fn key(target: Target) -> String {
    match target {
        Target::Goal(id) => format!("goal {id}"),
        Target::Event(id) => format!("event {id}"),
        Target::Task(id) => format!("task {id}"),
    }
}

impl Plan {
    pub fn review(&self) -> &Review {
        &self.review
    }

    /// Blocks that ended and that the user said nothing about were missed. They can still say
    /// otherwise.
    pub fn miss(&mut self, now: DateTime<Utc>) {
        for block in &mut self.blocks {
            if block.status == BlockStatus::Planned && block.span.end() + TIME_TO_SAY <= now {
                block.status = BlockStatus::Missed;
            }
        }
    }

    /// Whether this night's review hasn't been done. Going to an earlier time zone doesn't bring a
    /// night back.
    pub fn is_night_due(&self, night: NaiveDate) -> bool {
        self.review.night.is_none_or(|last| last < night)
    }

    pub fn reviewed(&mut self, night: NaiveDate, now: Timestamp) {
        self.review.night = Some(night);
        self.review.reviewed_at = Some(now);
        self.review.calls = 0;
    }

    /// When there's something to do next, if nothing happens before: the next night, or when a
    /// block turns out to be missed.
    pub fn next_review<Z: TimeZone>(&self, zone: &Z, now: DateTime<Utc>) -> DateTime<Utc> {
        let night = night_of(now.with_timezone(zone).naive_local());
        let next = night.checked_add_days(Days::new(1)).unwrap_or(night);
        let next = instant(zone, next.and_time(NIGHT_BEGINS), Pick::First);
        let planned = self.blocks.iter().filter(|block| block.status == BlockStatus::Planned);
        let missed = planned.map(|block| block.span.end() + TIME_TO_SAY);
        missed.chain([next]).min().unwrap_or(next).max(now)
    }

    /// Whether the model may be asked once more before the next night.
    pub fn may_ask(&self) -> bool {
        self.review.calls < MOST_CALLS
    }

    pub fn asked(&mut self) {
        self.review.calls += 1;
    }

    pub fn review_failed(&mut self, problem: Option<String>) {
        self.review.problem = problem;
    }

    /// Friday won't suggest anything for this by herself again.
    pub fn know(&mut self, target: Target) {
        self.review.known.insert(key(target));
    }

    /// New exams that nothing is planned for, and new assignments that nobody knows the length
    /// of, the most urgent first.
    pub fn to_prepare(&self, events: &[CalendarEvent], tasks: &[Task], now: DateTime<Utc>) -> Vec<Target> {
        let soon = |at: DateTime<Utc>| at > now && at < now + LOOK_AHEAD;
        let is_new = |target: Target| {
            let mut suggested = self.open().into_iter().flat_map(|open| &open.suggestions);
            !self.review.known.contains(&key(target)) && !suggested.any(|it| it.target == target)
        };
        let mut titles = BTreeSet::new();
        let mut exams: Vec<_> = events
            .iter()
            .filter(|event| event.status != EventStatus::Cancelled && !event.details.gone)
            .filter(|event| soon(event.span.start()) && is_exam(event.title.as_str()))
            .filter(|event| tasks.iter().all(|task| task.event != Some(event.id)))
            .collect();
        exams.sort_by_key(|event| event.span.start());
        // The first of a kind is enough for one night: a course can have a quiz every week.
        exams.retain(|event| titles.insert(event.title.as_str().to_lowercase()));
        let exams = exams
            .into_iter()
            .map(|event| (event.span.start().date_naive(), Target::Event(event.id)));
        let assignments = tasks.iter().filter_map(|task| {
            let is_open = matches!(task.status, TaskStatus::Todo | TaskStatus::InProgress);
            let is_imported = task.origin.external_id.is_some();
            let waits = is_open && is_imported && task.estimate.is_none();
            let due = task.due?.day();
            let day = now.date_naive();
            let in_time = due >= day && due < (now + LOOK_AHEAD).date_naive();
            (waits && in_time && !task.details.submitted && !task.details.gone).then_some((due, Target::Task(task.id)))
        });
        let mut all: Vec<_> = exams.chain(assignments).filter(|(_, target)| is_new(*target)).collect();
        all.sort_by_key(|(day, _)| *day);
        all.into_iter().map(|(_, target)| target).collect()
    }
}

#[cfg(test)]
mod tests {
    use chrono_tz::America::{New_York, Puerto_Rico};

    use super::*;
    use crate::planning::{Block, BlockId};
    use crate::schedule::TimeSpan;
    use crate::work::TaskId;

    fn local(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    fn at(text: &str) -> DateTime<Utc> {
        local(text).and_utc()
    }

    #[test]
    fn exams_are_known_by_their_words_in_both_languages() {
        for title in [
            "Calculus EXAM 2",
            "Examen final de Química",
            "2do parcial",
            "Prueba corta: límites",
            "Exa\u{301}men",
            "Quiz #3",
            "BIOL-3101 Midterm",
        ] {
            assert!(is_exam(title), "{title}");
        }
        for title in [
            "For example",
            "Latest news",
            "Comprobante",
            "Lab",
            "",
            "Final presentation",
        ] {
            assert!(!is_exam(title), "{title}");
        }
    }

    #[test]
    fn a_night_begins_at_three_and_is_done_once() {
        let mut plan = Plan::default();
        let monday = night_of(local("2027-01-12 02:59"));
        assert_eq!(monday.to_string(), "2027-01-11");
        assert_eq!(night_of(local("2027-01-12 03:00")).to_string(), "2027-01-12");
        assert!(plan.is_night_due(monday));
        plan.reviewed(monday, Timestamp::new(at("2027-01-11 12:00")));
        assert!(!plan.is_night_due(monday));
        // After days asleep, once is enough.
        assert!(plan.is_night_due(night_of(local("2027-01-15 08:00"))));
        assert!(!plan.is_night_due(night_of(local("2027-01-10 08:00"))));
    }

    #[test]
    fn it_wakes_for_the_night_or_for_a_block_that_ended() {
        let mut plan = Plan::default();
        let now = at("2027-01-11 16:00"); // noon there
        assert_eq!(plan.next_review(&Puerto_Rico, now), at("2027-01-12 07:00"));
        plan.blocks.push(Block {
            id: BlockId::new(),
            task: TaskId::new(),
            span: TimeSpan::new(at("2027-01-11 18:00"), at("2027-01-11 19:00")).unwrap(),
            status: BlockStatus::Planned,
            pinned: false,
        });
        assert_eq!(plan.next_review(&Puerto_Rico, now), at("2027-01-11 20:00"));
        plan.miss(at("2027-01-11 19:59"));
        assert_eq!(
            plan.blocks[0].status,
            BlockStatus::Planned,
            "there's time to say it was done"
        );
        plan.miss(at("2027-01-11 20:00"));
        assert_eq!(plan.blocks[0].status, BlockStatus::Missed);
        // The clocks go forward at 02:00 that night.
        let spring = at("2027-03-14 05:30");
        assert_eq!(plan.next_review(&New_York, spring), at("2027-03-14 07:00"));
    }

    #[test]
    fn the_model_is_asked_a_few_times_a_night_at_most() {
        let mut plan = Plan::default();
        let night = night_of(local("2027-01-11 08:00"));
        plan.reviewed(night, Timestamp::new(at("2027-01-11 08:00")));
        let asked = (0..100).take_while(|_| {
            let may = plan.may_ask();
            plan.asked();
            may
        });
        assert_eq!(asked.count(), 5);
        plan.reviewed(night.succ_opt().unwrap(), Timestamp::new(at("2027-01-12 08:00")));
        assert!(plan.may_ask());
    }
}
