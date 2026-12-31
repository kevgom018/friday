//! Use cases for the work board. Chat tools, the CLI and the app all save goals and tasks
//! here, so the rules are the same whoever asks.

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use friday_domain::Change;
use friday_domain::conversations::PrivateSources;
use friday_domain::events::DomainEvent;
use friday_domain::work::{
    Goal, GoalChanges, GoalId, GoalRepository, Task, TaskChanges, TaskId, TaskRepository, TaskStatus, forget_places,
    on_board, place,
};

use crate::ports::{Clock, EventPublisher};

pub struct WorkService {
    goals: Arc<dyn GoalRepository>,
    tasks: Arc<dyn TaskRepository>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
}

/// Everything on the work board.
pub struct Board {
    pub goals: Vec<Goal>,
    pub tasks: Vec<Task>,
}

impl WorkService {
    pub fn new(
        goals: Arc<dyn GoalRepository>,
        tasks: Arc<dyn TaskRepository>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            goals,
            tasks,
            events,
            clock,
        }
    }

    pub async fn board(&self, include_closed: bool) -> Result<Board> {
        Ok(Board {
            goals: self.goals.list(include_closed).await?,
            tasks: on_board(self.tasks.list(include_closed).await?),
        })
    }

    /// A goal's full id or a unique prefix of it.
    pub async fn resolve_goal(&self, given: &str) -> Result<GoalId> {
        match self.goals.ids_starting_with(&crate::prefix("goal", given)?).await?[..] {
            [id] => Ok(id),
            [] => bail!("no goal `{given}`"),
            _ => bail!("`{given}` matches more than one goal; give more of the id"),
        }
    }

    pub async fn resolve_task(&self, given: &str) -> Result<TaskId> {
        match self.tasks.ids_starting_with(&crate::prefix("task", given)?).await?[..] {
            [id] => Ok(id),
            [] => bail!("no task `{given}`"),
            _ => bail!("`{given}` matches more than one task; give more of the id"),
        }
    }

    pub async fn create_goal(&self, mut changes: GoalChanges) -> Result<Goal> {
        self.check_parent(None, &mut changes).await?;
        let goal = Goal::create(changes, self.clock.now())?;
        self.goals.add(&goal).await?;
        self.events.publish(DomainEvent::GoalSaved(goal.clone()));
        Ok(goal)
    }

    pub async fn edit_goal(&self, id: GoalId, mut changes: GoalChanges) -> Result<Goal> {
        self.check_parent(Some(id), &mut changes).await?;
        let now = self.clock.now();
        let goal = self
            .goals
            .update(id, &mut |goal| {
                goal.edit(changes.clone(), now);
                Ok(())
            })
            .await?
            .with_context(|| format!("no goal `{id}`"))?;
        self.events.publish(DomainEvent::GoalSaved(goal.clone()));
        Ok(goal)
    }

    pub async fn create_task(&self, changes: TaskChanges) -> Result<Task> {
        self.check_goal(&changes).await?;
        let task = Task::create(changes, self.clock.now())?;
        self.tasks.add(&task).await?;
        self.events.publish(DomainEvent::TaskSaved(task.clone()));
        Ok(task)
    }

    pub async fn edit_task(&self, id: TaskId, changes: TaskChanges) -> Result<Task> {
        self.check_goal(&changes).await?;
        let now = self.clock.now();
        let task = self
            .tasks
            .update(id, &mut |task| task.edit(changes.clone(), now))
            .await?
            .with_context(|| format!("no task `{id}`"))?;
        self.events.publish(DomainEvent::TaskSaved(task.clone()));
        Ok(task)
    }

    /// Puts a task before another of the same status on the board, or last.
    pub async fn place_task(&self, id: TaskId, before: Option<TaskId>) -> Result<Task> {
        self.tasks.arrange(&mut |tasks| place(tasks, id, before)).await?;
        self.events.publish(DomainEvent::TasksChanged);
        self.tasks.find(id).await?.with_context(|| format!("no task `{id}`"))
    }

    /// Puts the tasks of this status back in order of due date and priority.
    pub async fn sort_tasks(&self, status: TaskStatus) -> Result<()> {
        self.tasks
            .arrange(&mut |tasks| Ok(forget_places(tasks, status)))
            .await?;
        self.events.publish(DomainEvent::TasksChanged);
        Ok(())
    }

    /// Whose private content a goal may hold.
    pub async fn private_in_goal(&self, id: &str) -> Result<PrivateSources> {
        let goal = self.goals.find(self.resolve_goal(id).await?).await?;
        Ok(goal.map(|goal| goal.private.clone()).unwrap_or_default())
    }

    pub async fn private_in_task(&self, id: &str) -> Result<PrivateSources> {
        let task = self.tasks.find(self.resolve_task(id).await?).await?;
        Ok(task.map(|task| task.private()).unwrap_or_default())
    }

    /// Milestones are one level deep, so that a goal and its milestones can be read at a glance. A
    /// milestone's title may repeat what the goal's says, so it's as private.
    async fn check_parent(&self, id: Option<GoalId>, changes: &mut GoalChanges) -> Result<()> {
        let Change::Set(parent) = changes.parent else {
            return Ok(());
        };
        let goals = self.goals.list(true).await?;
        let Some(parent) = goals.iter().find(|goal| goal.id == parent) else {
            bail!("no goal `{parent}`");
        };
        if id == Some(parent.id) {
            bail!("a goal can't be a milestone of itself");
        }
        if parent.parent.is_some() {
            bail!("“{}” is a milestone itself, so it can't have any", parent.title);
        }
        if id.is_some() && goals.iter().any(|goal| goal.parent == id) {
            bail!("this goal has milestones, so it can't be one");
        }
        changes.private.add(&parent.private);
        Ok(())
    }

    /// A task can only serve a goal that exists. That spans two aggregates, so the use case
    /// checks it, not `Task`.
    async fn check_goal(&self, changes: &TaskChanges) -> Result<()> {
        if let Change::Set(id) = changes.goal
            && self.goals.find(id).await?.is_none()
        {
            bail!("no goal `{id}`");
        }
        Ok(())
    }
}
