//! Suggested work: the steps toward a goal or an exam, and how long an assignment takes. A model
//! suggests them, so nothing it says is taken as it is: it's read into these types, checked and
//! limited, and it only becomes a task when the user approves the plan that has it.

use std::collections::BTreeSet;

use anyhow::{Result, bail};

use super::draft::Todo;
use crate::conversations::PrivateSources;
use crate::schedule::EventId;
use crate::shared::Title;
use crate::work::{DueDate, Estimate, GoalId, Priority, TaskId};

/// More steps than this are a project, not a plan.
const MOST_STEPS: usize = 12;
/// What one step can take, in minutes.
const STEP_MINUTES: std::ops::RangeInclusive<u32> = 5..=20 * 60;
/// All the steps together. More is a mistake.
const MOST_MINUTES: u32 = 60 * 60;
const LONGEST_TITLE: usize = 120;

/// What to prepare for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Goal(GoalId),
    /// Such as an exam.
    Event(EventId),
    /// One that has no estimate, such as an assignment.
    Task(TaskId),
}

/// One step as the model gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    pub title: String,
    pub minutes: u32,
    /// 1 to 3. Anything else is normal.
    pub priority: Option<u8>,
}

/// A task that doesn't exist yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTask {
    pub title: Title,
    pub priority: Priority,
    /// The target's date: a step has none of its own.
    pub due: Option<DueDate>,
    /// Whose private content the title may repeat.
    pub private: PrivateSources,
}

/// What Friday suggests to add to the user's work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub target: Target,
    /// The id that the task has, or will have.
    pub task: TaskId,
    pub minutes: u32,
    /// Missing when it's an estimate for a task that's there already.
    pub new: Option<NewTask>,
}

impl Suggestion {
    /// The steps toward a goal or an event, as new tasks.
    pub fn tasks(
        target: Target,
        steps: &[Step],
        there: &[Title],
        due: Option<DueDate>,
        private: &PrivateSources,
    ) -> Result<Vec<Self>> {
        let checked = check(steps, there)?;
        let suggestion = |(title, minutes, priority)| Self {
            target,
            task: TaskId::new(),
            minutes,
            new: Some(NewTask {
                title,
                priority,
                due,
                private: private.clone(),
            }),
        };
        Ok(checked.into_iter().map(suggestion).collect())
    }

    /// How long a task takes: as long as its steps.
    pub fn estimate(task: TaskId, steps: &[Step]) -> Result<Self> {
        let checked = check(steps, &[])?;
        Ok(Self {
            target: Target::Task(task),
            task,
            minutes: checked.iter().map(|(_, minutes, _)| minutes).sum(),
            new: None,
        })
    }

    /// The work it would be. `priority` and `due` are those of a task that's there.
    pub fn todo(&self, priority: Priority, due: Option<DueDate>) -> Todo {
        Todo {
            task: self.task,
            minutes: self.minutes,
            priority: self.new.as_ref().map_or(priority, |new| new.priority),
            due: self.new.as_ref().map_or(due, |new| new.due),
        }
    }

    pub fn estimated(&self) -> Option<Estimate> {
        Estimate::from_minutes(self.minutes)
    }

    /// What the user wants it to say instead.
    pub fn edit(&mut self, title: Option<Title>, minutes: Option<u32>) -> Result<()> {
        if let Some(title) = title {
            match &mut self.new {
                Some(new) => new.title = title,
                None => bail!("this task is on the board already; change its title there"),
            }
        }
        if let Some(minutes) = minutes {
            if minutes == 0 || minutes > MOST_MINUTES {
                bail!("a task takes from 1 minute to {} hours", MOST_MINUTES / 60);
            }
            self.minutes = minutes;
        }
        Ok(())
    }
}

type Checked = (Title, u32, Priority);

/// Keeps what makes sense, and fails when nothing does. `there` is what's on the board already.
fn check(steps: &[Step], there: &[Title]) -> Result<Vec<Checked>> {
    let mut seen: BTreeSet<String> = there.iter().map(|title| title.as_str().to_lowercase()).collect();
    let mut checked = Vec::new();
    for step in steps {
        let Some(title) = one_line(&step.title) else { continue };
        if step.minutes == 0 || !seen.insert(title.as_str().to_lowercase()) {
            continue;
        }
        let minutes = step.minutes.clamp(*STEP_MINUTES.start(), *STEP_MINUTES.end());
        let priority = step.priority.and_then(|value| Priority::new(value).ok());
        checked.push((title, minutes.div_ceil(5) * 5, priority.unwrap_or(Priority::NORMAL)));
    }
    if checked.is_empty() {
        bail!("there's no usable step in this; every step needs a title of its own and its minutes");
    }
    if checked.len() > MOST_STEPS {
        bail!("{} steps are too many; make it {MOST_STEPS} at most", checked.len());
    }
    let total: u32 = checked.iter().map(|(_, minutes, _)| minutes).sum();
    if total > MOST_MINUTES {
        bail!(
            "these steps take {} hours together, and {} is the most",
            total / 60,
            MOST_MINUTES / 60
        );
    }
    Ok(checked)
}

/// A short title on one line, without control characters.
fn one_line(text: &str) -> Option<Title> {
    let words: Vec<_> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let line: String = words.join(" ").chars().take(LONGEST_TITLE).collect();
    Title::new(line.trim_end()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(title: &str, minutes: u32) -> Step {
        Step {
            title: title.into(),
            minutes,
            priority: None,
        }
    }

    fn goal() -> Target {
        Target::Goal(GoalId::new())
    }

    #[test]
    fn steps_are_cleaned_up_before_anyone_sees_them() {
        let steps = [
            step("  Review\nlimits\u{7} ", 47),
            step("review limits", 60),
            step("", 30),
            step("Practice", 0),
            step("Old exam", 90),
            Step {
                priority: Some(9),
                ..step(&"x".repeat(500), 1)
            },
        ];
        let there = [Title::new("Old Exam").unwrap()];
        let private = PrivateSources::from("moodle");
        let due = DueDate::parse("2027-01-22").ok();
        let made = Suggestion::tasks(goal(), &steps, &there, due, &private).unwrap();
        let said: Vec<_> = made
            .iter()
            .map(|it| (it.new.as_ref().unwrap().title.as_str().len(), it.minutes))
            .collect();
        assert_eq!(said, [("Review limits".len(), 50), (LONGEST_TITLE, 5)]);
        assert!(made.iter().all(|it| {
            let new = it.new.as_ref().unwrap();
            new.due == due && new.private == private && new.priority == Priority::NORMAL
        }));
    }

    #[test]
    fn nonsense_is_refused() {
        let tasks = |steps: &[Step]| Suggestion::tasks(goal(), steps, &[], None, &PrivateSources::default());
        assert!(tasks(&[]).is_err());
        assert!(tasks(&[step(" ", 60)]).is_err());
        let many: Vec<_> = (0..13).map(|n| step(&format!("Step {n}"), 30)).collect();
        assert!(tasks(&many).unwrap_err().to_string().contains("too many"));
        let long: Vec<_> = (0..4).map(|n| step(&format!("Step {n}"), u32::MAX)).collect();
        assert!(tasks(&long).unwrap_err().to_string().contains("80 hours"));
    }

    #[test]
    fn an_assignment_takes_as_long_as_its_steps() {
        let task = TaskId::new();
        let steps = [step("Read", 40), step("Write", 90)];
        let mut made = Suggestion::estimate(task, &steps).unwrap();
        assert_eq!((made.task, made.minutes, made.new.is_none()), (task, 130, true));
        assert!(made.edit(Title::new("Mine").ok(), None).is_err());
        assert!(made.edit(None, Some(0)).is_err());
        made.edit(None, Some(75)).unwrap();
        assert_eq!(made.minutes, 75);
    }
}
