//! The order of tasks on the board: soonest due first, then by priority, unless the user put a
//! column in an order of their own.

use anyhow::{Result, bail};

use super::{Task, TaskId, TaskStatus};

/// Open tasks first, soonest due first, then by priority. Paused ones come after the other open ones.
pub fn by_due(mut tasks: Vec<Task>) -> Vec<Task> {
    tasks.sort_by_cached_key(|task| {
        (
            matches!(task.status, TaskStatus::Done | TaskStatus::Dropped),
            task.status == TaskStatus::Paused,
            // Without a date, last. A day comes before a time on it.
            task.due.is_none(),
            task.due.map(|due| due.to_string()),
            task.priority.value(),
            task.created_at,
        )
    });
    tasks
}

/// [`by_due`], and within each status the order that the user gave it. A task that they haven't placed
/// since then goes where its date says: before the first one that's due after it.
pub fn on_board(tasks: Vec<Task>) -> Vec<Task> {
    let mut tasks: Vec<_> = by_due(tasks).into_iter().map(Some).collect();
    for status in TaskStatus::ALL {
        // Only the tasks of this status change places with each other.
        let is_here = |task: &Option<Task>| task.as_ref().is_some_and(|task| task.status == *status);
        let slots: Vec<_> = (0..tasks.len()).filter(|slot| is_here(&tasks[*slot])).collect();
        let here = slots.iter().filter_map(|slot| tasks[*slot].take()).collect();
        for (slot, task) in slots.iter().zip(merge(here)) {
            tasks[*slot] = Some(task);
        }
    }
    tasks.into_iter().flatten().collect()
}

/// One column, which comes in order of due date.
fn merge(column: Vec<Task>) -> Vec<Task> {
    let (mut placed, others): (Vec<_>, Vec<_>) = column
        .into_iter()
        .enumerate()
        .partition(|(_, task)| task.place.is_some());
    placed.sort_by_key(|(due, task)| (task.place, *due));
    let mut others = others.into_iter().peekable();
    let mut merged = Vec::new();
    for (due, task) in placed {
        while let Some((_, sooner)) = others.next_if(|(other, _)| *other < due) {
            merged.push(sooner);
        }
        merged.push(task);
    }
    merged.extend(others.map(|(_, task)| task));
    merged
}

/// Puts `id` before another task of its column, or last. The column then stays in the order that the
/// user sees, so this returns every task there whose place is new.
pub fn place(tasks: Vec<Task>, id: TaskId, before: Option<TaskId>) -> Result<Vec<Task>> {
    let Some(status) = tasks.iter().find(|task| task.id == id).map(|task| task.status) else {
        bail!("no task `{id}`");
    };
    let mut column: Vec<_> = on_board(tasks)
        .into_iter()
        .filter(|task| task.status == status)
        .collect();
    if before != Some(id) {
        let from = column.iter().position(|task| task.id == id);
        let moved = from.map(|from| column.remove(from));
        let to = match before {
            None => column.len(),
            Some(before) => match column.iter().position(|task| task.id == before) {
                Some(to) => to,
                None => bail!("both tasks need the same status to go one before the other"),
            },
        };
        column.splice(to..to, moved);
    }
    Ok(renumber(column, |index| Some(index as u32)))
}

/// Back to the order of due date and priority. Returns the tasks that change.
pub fn forget_places(tasks: Vec<Task>, status: TaskStatus) -> Vec<Task> {
    renumber(tasks.into_iter().filter(|task| task.status == status).collect(), |_| {
        None
    })
}

fn renumber(column: Vec<Task>, place: impl Fn(usize) -> Option<u32>) -> Vec<Task> {
    let numbered = column.into_iter().enumerate().filter_map(|(index, mut task)| {
        let is_new = task.place != place(index);
        // Not an edit: `updated_at` stays.
        task.state.place = place(index);
        is_new.then_some(task)
    });
    numbered.collect()
}

#[cfg(test)]
mod tests {
    use super::super::{DueDate, Priority, TaskChanges};
    use super::*;
    use crate::shared::{Change, Timestamp, Title};

    fn now() -> Timestamp {
        Timestamp::parse("2027-01-01T00:00:00Z").unwrap()
    }

    fn task(title: &str, due: &str, priority: Priority, status: TaskStatus) -> Task {
        let changes = TaskChanges {
            title: Some(Title::new(title).unwrap()),
            due: DueDate::parse(due).map(Change::Set).unwrap_or_default(),
            priority: Some(priority),
            status: Some(status),
            ..Default::default()
        };
        Task::create(changes, now()).unwrap()
    }

    fn todo(title: &str, due: &str) -> Task {
        task(title, due, Priority::NORMAL, TaskStatus::Todo)
    }

    fn titles(tasks: &[Task]) -> Vec<&str> {
        tasks.iter().map(|task| task.title.as_str()).collect()
    }

    /// Saves what changed, as the repository does.
    fn save(tasks: &mut [Task], changed: Vec<Task>) {
        for new in changed {
            let old = tasks.iter_mut().find(|task| task.id == new.id).unwrap();
            *old = new;
        }
    }

    #[test]
    fn soonest_first_then_by_priority_and_closed_ones_last() {
        let tasks = vec![
            task("done", "2027-01-01", Priority::HIGH, TaskStatus::Done),
            task("paused", "2027-01-01", Priority::HIGH, TaskStatus::Paused),
            todo("some day", ""),
            task("low", "2027-01-05", Priority::LOW, TaskStatus::Todo),
            task("high", "2027-01-05", Priority::HIGH, TaskStatus::InProgress),
            todo("evening", "2027-01-05T18:00"),
        ];
        let order = ["high", "low", "evening", "some day", "paused", "done"];
        assert_eq!(titles(&by_due(tasks.clone())), order);
        assert_eq!(titles(&on_board(tasks)), order);
    }

    #[test]
    fn a_placed_task_stays_and_new_ones_go_where_their_date_says() {
        let mut tasks = vec![
            todo("a", "2027-01-01"),
            todo("b", "2027-01-03"),
            todo("c", "2027-01-05"),
        ];
        let [a, c] = [tasks[0].id, tasks[2].id];
        let changed = place(tasks.clone(), c, Some(a)).unwrap();
        save(&mut tasks, changed);
        assert_eq!(titles(&on_board(tasks.clone())), ["c", "a", "b"]);

        tasks.push(todo("soon", "2027-01-02"));
        tasks.push(todo("late", "2027-01-09"));
        tasks.push(task("other column", "2027-01-01", Priority::NORMAL, TaskStatus::Paused));
        let order = ["soon", "c", "a", "b", "late", "other column"];
        assert_eq!(titles(&on_board(tasks.clone())), order);

        let changed = place(tasks.clone(), c, None).unwrap();
        save(&mut tasks, changed);
        assert_eq!(
            titles(&on_board(tasks.clone())),
            ["soon", "a", "b", "late", "c", "other column"]
        );
        assert!(
            place(tasks.clone(), c, Some(c)).unwrap().is_empty(),
            "it's there already"
        );

        let changed = forget_places(tasks.clone(), TaskStatus::Todo);
        save(&mut tasks, changed);
        assert_eq!(titles(&on_board(tasks))[..3], ["a", "soon", "b"]);
    }

    #[test]
    fn a_place_belongs_to_one_column() {
        let mut tasks = vec![
            todo("a", "2027-01-01"),
            task("b", "", Priority::NORMAL, TaskStatus::Paused),
        ];
        let [a, b] = [tasks[0].id, tasks[1].id];
        assert!(place(tasks.clone(), a, Some(b)).is_err());
        assert!(place(tasks.clone(), TaskId::new(), None).is_err());
        let changed = place(tasks.clone(), a, None).unwrap();
        save(&mut tasks, changed);
        assert_eq!(tasks[0].updated_at, now());
        assert!(tasks[0].place.is_some());
        let to = |status| TaskChanges {
            status: Some(status),
            ..Default::default()
        };
        tasks[0].edit(to(TaskStatus::Todo), now()).unwrap();
        assert!(tasks[0].place.is_some());
        tasks[0].edit(to(TaskStatus::InProgress), now()).unwrap();
        assert_eq!(tasks[0].place, None);
    }
}
