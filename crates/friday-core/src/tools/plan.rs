//! Planning, for the model. It can have a plan made and see it. Approving one isn't among its
//! tools, so nothing that it reads can talk it into that (docs/decisions/0031-plans-are-proposals.md).

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use friday_application::planning::{PlanService, PlanView};
use friday_application::ports::{Tool, ToolContext, ToolOutput, ToolRegistry, ToolSpec};
use friday_domain::planning::Step;
use friday_protocol::PlanLimits;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{parse, records, spec};
use crate::convert::plan as convert;

pub fn register_plan_tools(registry: &mut ToolRegistry, plans: Arc<PlanService>) {
    registry.register(ViewPlan(plans.clone()));
    registry.register(MakePlan(plans));
}

fn output(view: &PlanView) -> Result<ToolOutput> {
    let blocks = view.blocks.iter().map(|block| block.task);
    let proposal = view.proposal.iter();
    let proposed = proposal.flat_map(|open| {
        let changes = open.changes.iter().map(|change| change.task());
        let short = open.short.iter().map(|short| short.task);
        let later = open.later.iter().map(|later| later.task);
        let suggested = open.suggestions.iter().map(|suggestion| suggestion.task);
        suggested
            .chain(changes)
            .chain(short)
            .chain(later)
            .chain(open.overdue.iter().copied())
    });
    let tasks: Vec<_> = blocks.chain(proposed).filter_map(|id| view.tasks.get(&id)).collect();
    let summary = format!(
        "{} blocks, {} proposed changes",
        view.blocks.len(),
        view.proposal.as_ref().map_or(0, |open| open.changes.len())
    );
    let text = serde_json::to_string(&convert::plan(view))?;
    Ok(records(text, tasks.iter().map(|task| task.private.clone()), summary))
}

struct ViewPlan(Arc<PlanService>);

#[async_trait]
impl Tool for ViewPlan {
    fn spec(&self) -> ToolSpec {
        spec(
            "view_plan",
            "See when the user's work is planned (blocks), and the proposal that waits for their answer, if any. \
             A change without `from` is a new block, and one without `to` takes a block out.",
            json!({}),
            &[],
        )
    }

    async fn call(&self, _input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        output(&self.0.view(None, None).await?)
    }
}

#[derive(Deserialize)]
struct Input {
    #[serde(flatten)]
    limits: PlanLimits,
    prepare_for: Option<String>,
    #[serde(default)]
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Task {
    title: String,
    minutes: u32,
    priority: Option<u8>,
}

impl From<Task> for Step {
    fn from(task: Task) -> Self {
        Self {
            title: task.title,
            minutes: task.minutes,
            priority: task.priority,
        }
    }
}

struct MakePlan(Arc<PlanService>);

#[async_trait]
impl Tool for MakePlan {
    fn spec(&self) -> ToolSpec {
        spec(
            "make_plan",
            "Work out when to do the open tasks that have an estimate, around the user's events, routines and \
             sleep, and propose it to the user. You don't choose times: this does. It only makes a proposal. The \
             user approves, changes or declines it on the work board in the app, or with `friday plan`; you can't, \
             so never say that something is planned before they did. Tell the user in a few words what it proposes, \
             and always what's `short` (minutes that don't fit before a deadline), with the `ways_out`: ask which \
             one they want, or whether to lower an estimate. `later` says when preparing begins for what's far away. \
             To break a goal or an event such as an exam into work, or to estimate an assignment that has no \
             estimate, give its id as `prepare_for` with the steps as `tasks`: 3 to 8 concrete ones with realistic \
             minutes. They become tasks when the user approves the plan, so don't save them yourself.",
            json!({
                "prepare_for": { "type": "string", "description": "The id of a goal, an event, or a task without an estimate. Needs `tasks`." },
                "tasks": {
                    "type": "array",
                    "description": "The steps, only with `prepare_for`. For an assignment, how long all of them take becomes its estimate.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string" },
                            "minutes": { "type": "integer" },
                            "priority": { "type": "integer", "description": "1 high, 2 normal, 3 low" }
                        },
                        "required": ["title", "minutes"]
                    }
                },
                "daily_minutes": { "type": "integer", "description": "Work at most this much a day, for this plan only. Leave out unless the user agreed." },
                "buffer_hours": { "type": "integer", "description": "Finish this many hours before each deadline, for this plan only. Leave out unless the user agreed." }
            }),
            &[],
        )
    }

    async fn call(&self, input: Value, context: &ToolContext) -> Result<ToolOutput> {
        let Input {
            limits,
            prepare_for,
            tasks,
        } = parse(input)?;
        match prepare_for {
            Some(item) => {
                if limits != PlanLimits::default() {
                    bail!("prepare first, and then make the plan again with these limits");
                }
                let steps: Vec<_> = tasks.into_iter().map(Step::from).collect();
                output(&self.0.suggest(&item, &steps, &context.private).await?)
            }
            None if !tasks.is_empty() => bail!("`tasks` needs `prepare_for`: what are they for?"),
            None => output(&self.0.make(convert::to_limits(limits)).await?),
        }
    }
}
