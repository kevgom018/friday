//! Goals and tasks.

use anyhow::{Context, Result};
use async_trait::async_trait;
use friday_domain::Title;
use friday_domain::schedule::EventId;
use friday_domain::web::WebAddress;
use friday_domain::work::{
    Arrange, DueDate, Edit, Estimate, Goal, GoalId, GoalRepository, GoalState, GoalStatus, Material, MaterialKind,
    Origin, Priority, Reconcile, SourceDetails, TargetDate, Task, TaskId, TaskRepository, TaskState, TaskStatus,
    by_due,
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use super::{Database, private, read, read_optional, timestamp, title};

const GOAL_COLUMNS: &str = "id, title, notes, status, priority, target_date, created_at, updated_at, private_sources, \
     parent_id";
const TASK_COLUMNS: &str = "id, title, notes, status, priority, due, estimate_minutes, goal_id, source, external_id, created_at, updated_at, \
     description, link, submitted, gone, event_id, private_sources, material, place";

fn priority(value: u8) -> rusqlite::Result<Priority> {
    read(value.to_string(), |_| Priority::new(value))
}

fn goal_row(row: &Row<'_>) -> rusqlite::Result<Goal> {
    Ok(Goal::restore(GoalState {
        id: read(row.get(0)?, GoalId::parse)?,
        title: title(row.get(1)?)?,
        notes: row.get(2)?,
        status: read(row.get(3)?, GoalStatus::parse)?,
        priority: priority(row.get(4)?)?,
        target_date: read_optional(row.get(5)?, TargetDate::parse)?,
        created_at: timestamp(row.get(6)?)?,
        updated_at: timestamp(row.get(7)?)?,
        private: private(row.get(8)?),
        parent: read_optional(row.get(9)?, GoalId::parse)?,
    }))
}

fn task_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task::restore(TaskState {
        id: read(row.get(0)?, TaskId::parse)?,
        title: title(row.get(1)?)?,
        notes: row.get(2)?,
        status: read(row.get(3)?, TaskStatus::parse)?,
        priority: priority(row.get(4)?)?,
        due: read_optional(row.get(5)?, DueDate::parse)?,
        estimate: row.get::<_, Option<u32>>(6)?.and_then(Estimate::from_minutes),
        goal: read_optional(row.get(7)?, GoalId::parse)?,
        origin: Origin {
            source: row.get(8)?,
            external_id: row.get(9)?,
        },
        created_at: timestamp(row.get(10)?)?,
        updated_at: timestamp(row.get(11)?)?,
        details: SourceDetails {
            description: row.get(12)?,
            link: row.get(13)?,
            submitted: row.get(14)?,
            gone: row.get(15)?,
        },
        event: read_optional(row.get(16)?, EventId::parse)?,
        private: private(row.get(17)?),
        material: read(row.get(18)?, material)?,
        place: row.get(19)?,
    }))
}

fn material(json: &str) -> Result<Vec<Material>> {
    let pages: Vec<Value> = serde_json::from_str(json)?;
    let page = |page: &Value| {
        let text = |name: &str| page[name].as_str().with_context(|| format!("a page without `{name}`"));
        Ok(Material {
            kind: MaterialKind::parse(text("kind")?)?,
            title: Title::new(text("title")?)?,
            address: WebAddress::parse(text("link")?)?,
            why: page["why"].as_str().map(str::to_string),
        })
    };
    pages.iter().map(page).collect()
}

fn material_json(pages: &[Material]) -> String {
    let page = |page: &Material| {
        json!({
            "kind": page.kind.as_str(),
            "title": page.title.as_str(),
            "link": page.address.as_str(),
            "why": page.why,
        })
    };
    Value::from_iter(pages.iter().map(page)).to_string()
}

fn find_goal(db: &Connection, id: GoalId) -> Result<Option<Goal>> {
    let sql = format!("SELECT {GOAL_COLUMNS} FROM goals WHERE id = ?1");
    Ok(db.query_row(&sql, [id.to_string()], goal_row).optional()?)
}

fn save_goal(db: &Connection, goal: &Goal) -> Result<()> {
    db.execute(
        "INSERT INTO goals (id, title, notes, status, priority, target_date, created_at, updated_at,
                            private_sources, parent_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (id) DO UPDATE SET title = ?2, notes = ?3, status = ?4, priority = ?5,
             target_date = ?6, updated_at = ?8, private_sources = ?9, parent_id = ?10",
        params![
            goal.id.to_string(),
            goal.title.as_str(),
            goal.notes,
            goal.status.as_str(),
            goal.priority.value(),
            goal.target_date.map(|date| date.to_string()),
            goal.created_at.to_string(),
            goal.updated_at.to_string(),
            goal.private.to_string(),
            goal.parent.map(|id| id.to_string()),
        ],
    )?;
    Ok(())
}

pub(super) fn find_task(db: &Connection, id: TaskId) -> Result<Option<Task>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1");
    Ok(db.query_row(&sql, [id.to_string()], task_row).optional()?)
}

fn all_tasks(db: &Connection, include_closed: bool) -> Result<Vec<Task>> {
    let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE ?1 OR status IN ('todo', 'in_progress', 'paused')");
    let mut statement = db.prepare(&sql)?;
    let rows = statement.query_map([include_closed], task_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn save_task(db: &Connection, task: &Task) -> Result<()> {
    db.execute(
        "INSERT INTO tasks (id, title, notes, status, priority, due, estimate_minutes, goal_id, source,
                            external_id, created_at, updated_at, description, link, submitted, gone, event_id,
                            private_sources, material, place)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
         ON CONFLICT (id) DO UPDATE SET title = ?2, notes = ?3, status = ?4, priority = ?5, due = ?6,
             estimate_minutes = ?7, goal_id = ?8, updated_at = ?12, description = ?13, link = ?14,
             submitted = ?15, gone = ?16, event_id = ?17, private_sources = ?18, material = ?19,
             place = ?20",
        params![
            task.id.to_string(),
            task.title.as_str(),
            task.notes,
            task.status.as_str(),
            task.priority.value(),
            task.due.map(|due| due.to_string()),
            task.estimate.map(Estimate::minutes),
            task.goal.map(|id| id.to_string()),
            task.origin.source,
            task.origin.external_id,
            task.created_at.to_string(),
            task.updated_at.to_string(),
            task.details.description,
            task.details.link,
            task.details.submitted,
            task.details.gone,
            task.event.map(|id| id.to_string()),
            task.private.to_string(),
            material_json(&task.material),
            task.place,
        ],
    )?;
    Ok(())
}

#[async_trait]
impl GoalRepository for Database {
    async fn add(&self, goal: &Goal) -> Result<()> {
        save_goal(&self.db(), goal)
    }

    async fn find(&self, id: GoalId) -> Result<Option<Goal>> {
        find_goal(&self.db(), id)
    }

    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<GoalId>> {
        let ids = Database::ids_starting_with(self, "goals", prefix)?;
        ids.iter().map(|id| GoalId::parse(id)).collect()
    }

    async fn list(&self, include_closed: bool) -> Result<Vec<Goal>> {
        let sql = format!(
            "SELECT {GOAL_COLUMNS} FROM goals
             WHERE ?1 OR status IN ('active', 'paused')
             ORDER BY status = 'paused', priority, COALESCE(target_date, '9999'), created_at"
        );
        let db = self.db();
        let mut statement = db.prepare(&sql)?;
        let rows = statement.query_map([include_closed], goal_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    async fn update(&self, id: GoalId, edit: Edit<'_, Goal>) -> Result<Option<Goal>> {
        self.write(|tx| {
            let Some(mut goal) = find_goal(tx, id)? else {
                return Ok(None);
            };
            edit(&mut goal)?;
            save_goal(tx, &goal)?;
            Ok(Some(goal))
        })
    }
}

#[async_trait]
impl TaskRepository for Database {
    async fn add(&self, task: &Task) -> Result<()> {
        save_task(&self.db(), task)
    }

    async fn find(&self, id: TaskId) -> Result<Option<Task>> {
        find_task(&self.db(), id)
    }

    async fn ids_starting_with(&self, prefix: &str) -> Result<Vec<TaskId>> {
        let ids = Database::ids_starting_with(self, "tasks", prefix)?;
        ids.iter().map(|id| TaskId::parse(id)).collect()
    }

    async fn list(&self, include_closed: bool) -> Result<Vec<Task>> {
        Ok(by_due(all_tasks(&self.db(), include_closed)?))
    }

    async fn update(&self, id: TaskId, edit: Edit<'_, Task>) -> Result<Option<Task>> {
        self.write(|tx| {
            let Some(mut task) = find_task(tx, id)? else {
                return Ok(None);
            };
            edit(&mut task)?;
            save_task(tx, &task)?;
            Ok(Some(task))
        })
    }

    async fn import(&self, source: &str, reconcile: Reconcile<'_, Task>) -> Result<usize> {
        self.write(|tx| {
            let here = {
                let sql = format!("SELECT {TASK_COLUMNS} FROM tasks WHERE source = ?1");
                let mut statement = tx.prepare(&sql)?;
                let rows = statement.query_map([source], task_row)?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let changed = reconcile(here);
            for task in &changed {
                save_task(tx, task)?;
            }
            Ok(changed.len())
        })
    }

    async fn arrange(&self, arrange: Arrange<'_>) -> Result<()> {
        self.write(|tx| {
            for task in &arrange(all_tasks(tx, true)?)? {
                save_task(tx, task)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::work::{
        GoalChanges, ImportWindow, ImportedTask, TaskChanges, TaskImport, parse_date, place, reconcile_tasks,
    };
    use friday_domain::{Change, Timestamp, Title};

    use super::*;

    fn now() -> Timestamp {
        Timestamp::parse("2027-01-01T00:00:00Z").unwrap()
    }

    fn goal(title: &str, priority: Priority) -> Goal {
        let changes = GoalChanges {
            title: Some(Title::new(title).unwrap()),
            priority: Some(priority),
            ..Default::default()
        };
        Goal::create(changes, now()).unwrap()
    }

    #[tokio::test]
    async fn tasks_round_trip_with_every_field() {
        let database = Database::open_in_memory().unwrap();
        let goal = goal("Pass Calculus II", Priority::HIGH);
        GoalRepository::add(&database, &goal).await.unwrap();
        let changes = TaskChanges {
            title: Some(Title::new("Review chapter 7").unwrap()),
            notes: Change::Set("pages 200-240".into()),
            due: Change::Set(DueDate::parse("2027-01-15T18:00").unwrap()),
            estimate: Change::Set(Estimate::from_minutes(90).unwrap()),
            goal: Change::Set(goal.id),
            ..Default::default()
        };
        let task = Task::create(changes, now()).unwrap();
        TaskRepository::add(&database, &task).await.unwrap();
        assert_eq!(
            TaskRepository::find(&database, task.id).await.unwrap(),
            Some(task.clone())
        );

        let done = TaskChanges {
            status: Some(TaskStatus::Done),
            ..Default::default()
        };
        let edit = &mut |task: &mut Task| task.edit(done.clone(), now());
        TaskRepository::update(&database, task.id, edit).await.unwrap().unwrap();
        assert!(TaskRepository::list(&database, false).await.unwrap().is_empty());
        assert_eq!(TaskRepository::list(&database, true).await.unwrap().len(), 1);

        let to_the_end = &mut |tasks| place(tasks, task.id, None);
        TaskRepository::arrange(&database, to_the_end).await.unwrap();
        let placed = TaskRepository::find(&database, task.id).await.unwrap().unwrap();
        assert_eq!(placed.place, Some(0));
    }

    #[tokio::test]
    async fn imported_tasks_are_saved_with_what_their_source_says() {
        let database = Database::open_in_memory().unwrap();
        let mine = TaskChanges {
            title: Some(Title::new("Mine").unwrap()),
            ..Default::default()
        };
        TaskRepository::add(&database, &Task::create(mine, now()).unwrap())
            .await
            .unwrap();
        let day = |text| parse_date(text).unwrap();
        let window = ImportWindow {
            from: day("2027-01-01"),
            to: day("2027-06-30"),
        };
        let import = TaskImport {
            tasks: vec![ImportedTask {
                external_id: "assign:7".into(),
                title: Title::new("Essay").unwrap(),
                due: Some(DueDate::parse("2027-02-01T23:59").unwrap()),
                description: Some("Two pages".into()),
                link: Some("https://moodle.example/7".into()),
                submitted: Some(true),
            }],
            ..Default::default()
        };
        let run = async || {
            let reconcile = &mut |here: Vec<Task>| reconcile_tasks("moodle", here, &import, window, now());
            TaskRepository::import(&database, "moodle", reconcile).await.unwrap()
        };
        assert_eq!((run().await, run().await), (1, 0));
        let all = TaskRepository::list(&database, true).await.unwrap();
        assert_eq!(all.len(), 2);
        let essay = &all[0];
        assert!(essay.origin.is_imported());
        assert_eq!(essay.details.description.as_deref(), Some("Two pages"));
        assert_eq!(essay.details.link.as_deref(), Some("https://moodle.example/7"));
        assert!(essay.details.submitted && !essay.details.gone);
    }

    #[tokio::test]
    async fn goals_sort_and_close() {
        let database = Database::open_in_memory().unwrap();
        let low = goal("Learn guitar", Priority::LOW);
        let high = goal("Graduate", Priority::HIGH);
        for goal in [&low, &high] {
            GoalRepository::add(&database, goal).await.unwrap();
        }
        let ids = async || {
            let goals = GoalRepository::list(&database, false).await.unwrap();
            goals.iter().map(|goal| goal.id).collect::<Vec<_>>()
        };
        assert_eq!(ids().await, [high.id, low.id]);
        let edit = &mut |goal: &mut Goal| {
            let dropped = GoalChanges {
                status: Some(GoalStatus::Dropped),
                ..Default::default()
            };
            goal.edit(dropped, now());
            Ok(())
        };
        GoalRepository::update(&database, low.id, edit).await.unwrap();
        assert_eq!(ids().await, [high.id]);
    }
}
