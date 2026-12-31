//! Use case: Friday looks at the plan again by herself, and proposes another if that helps. She
//! does it every night, when something arrives from an account, and when a block is missed or
//! skipped.
//!
//! Nobody is there, so this can only propose. There are no tools here, no searches, and nothing
//! that writes outside Friday's own records. What needs no model comes first, so a night without
//! a connection still gives a plan.

use std::time::Duration;

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use friday_domain::Timestamp;
use friday_domain::events::DomainEvent;
use friday_domain::planning::{Plan, Suggestion, Target, night_of};
use serde_json::json;
use tokio::sync::Notify;
use tokio::time::sleep;

use super::{Facts, PlanService, suggest};
use crate::ports::Models;

/// Timers stand still while the computer sleeps, so the clock is looked at this often.
const LOOK_AT_THE_CLOCK: Duration = Duration::from_secs(10 * 60);
/// The accounts get to say what's new first.
const START: Duration = Duration::from_secs(2);
/// Several changes in a row become one round.
const PAUSE: Duration = Duration::from_secs(1);
/// After the model couldn't be asked, doubling up to `LONGEST_RETRY`.
const RETRY: TimeDelta = TimeDelta::minutes(30);
const LONGEST_RETRY: TimeDelta = TimeDelta::hours(8);

/// Where the models come from. Getting them can fail, or take as long as the user takes to unlock
/// the keychain.
#[async_trait]
pub trait ModelSource: Send + Sync {
    async fn models(&self) -> Result<Models>;
}

/// The model couldn't be asked, as opposed to what it said being of no use.
#[derive(Debug)]
struct Unreachable(anyhow::Error);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Friday couldn't ask the model how to prepare for what's new, and will try again: {:#}",
            self.0
        )
    }
}

impl std::error::Error for Unreachable {}

enum Asked {
    Everything,
    /// There's more, but no more tries before the next night.
    Enough,
}

impl Facts {
    /// Puts a new proposal before the user if there's news, and takes back one that's no longer
    /// right. Returns what to note in the audit log, if there's a new one.
    fn renew(&self, plan: &mut Plan, new: &[Suggestion]) -> Option<String> {
        let now = Timestamp::new(self.now);
        let open = plan.open().cloned();
        let limits = open.as_ref().map(|open| open.limits).unwrap_or_default();
        let old = open.iter().flat_map(|open| &open.suggestions);
        let old = old.filter(|old| new.iter().all(|new| new.target != old.target));
        let all: Vec<_> = old.chain(new).cloned().collect();
        let facts = self.with(&all, limits);
        let situation = facts.situation(plan.blocks());
        if let Some(open) = &open
            && new.is_empty()
            && facts.suggestions.len() == open.suggestions.len()
            && situation.is_current(&Local, open)
        {
            return None;
        }
        let picked = open.as_ref().map(|open| open.changes.as_slice()).unwrap_or_default();
        let draft = situation.redraft(&Local, picked);
        let nothing = draft.changes.is_empty() && draft.short.is_empty() && draft.suggestions.is_empty();
        if nothing {
            plan.withdraw(now);
            return None;
        }
        // What the user declined doesn't come back until something is different.
        if open.is_none() && new.is_empty() && !plan.is_news(&draft.needs) {
            return None;
        }
        let ways_out = facts.ways_out(plan, &draft);
        let detail = super::describe(&draft.suggestions, &draft.changes);
        plan.propose(draft, ways_out, limits, now);
        Some(detail)
    }
}

impl PlanService {
    /// Runs for as long as Friday does. `changed` wakes it when the plan did, or when something
    /// arrived.
    pub async fn keep_reviewing(&self, source: &dyn ModelSource, changed: &Notify) {
        sleep(START).await;
        let mut wait = RETRY;
        let mut ask_from = DateTime::<Utc>::MIN_UTC;
        loop {
            let now = self.clock.now().instant();
            if let Err(err) = self.review().await {
                tracing::warn!("couldn't look at the plan again: {err:#}");
            }
            if now >= ask_from {
                match self.look_at_news(source).await {
                    Ok(()) => wait = RETRY,
                    Err(err) => {
                        tracing::warn!("{err:#}");
                        ask_from = now + wait;
                        wait = (wait * 2).min(LONGEST_RETRY);
                    }
                }
            }
            let next = self.plans.load().await.ok().map(|plan| plan.next_review(&Local, now));
            let until = next
                .and_then(|next| (next - now).to_std().ok())
                .unwrap_or(LOOK_AT_THE_CLOCK);
            tokio::select! {
                // A second more, so that it isn't still a moment before.
                _ = sleep((until + PAUSE).min(LOOK_AT_THE_CLOCK)) => {}
                _ = changed.notified() => sleep(PAUSE).await,
            }
        }
    }

    /// Looks at the plan once: which blocks were missed, and whether another plan is needed.
    /// Needs no model.
    pub async fn review(&self) -> Result<()> {
        let facts = self.facts().await?;
        let night = self.tonight(&facts);
        let (mut detail, mut is_night) = (None, false);
        let plan = self
            .update_if_changed(&mut |plan| {
                plan.miss(facts.now);
                detail = facts.renew(plan, &[]);
                is_night = plan.is_night_due(night);
                if is_night {
                    plan.reviewed(night, Timestamp::new(facts.now));
                }
                Ok(())
            })
            .await?;
        if is_night {
            tracing::info!("looked at the plan for the night");
        }
        self.record_own(&plan, detail).await;
        Ok(())
    }

    fn tonight(&self, facts: &Facts) -> NaiveDate {
        night_of(facts.now.with_timezone(&Local).naive_local())
    }

    /// Asks the model how to prepare for exams that nothing is planned for, and how long new
    /// assignments take, a few a night. Each is asked about once, whatever the user answers.
    pub async fn look_at_news(&self, source: &dyn ModelSource) -> Result<()> {
        let result = self.ask_about_news(source).await;
        let problem = match &result {
            Ok(Asked::Everything) => None,
            // What went wrong before is still so.
            Ok(Asked::Enough) => return Ok(()),
            Err(err) => Some(format!("{err:#}")),
        };
        self.update_if_changed(&mut |plan| {
            plan.review_failed(problem.clone());
            Ok(())
        })
        .await?;
        result.map(drop)
    }

    async fn ask_about_news(&self, source: &dyn ModelSource) -> Result<Asked> {
        if !self.settings.load().await?.planner.suggest {
            return Ok(Asked::Everything);
        }
        let facts = self.facts().await?;
        let plan = self.plans.load().await?;
        let found = plan.to_prepare(&facts.events, &facts.tasks, facts.now);
        if found.is_empty() {
            return Ok(Asked::Everything);
        }
        if !plan.may_ask() {
            return Ok(Asked::Enough);
        }
        let models = source.models().await.map_err(Unreachable)?;
        let mut new: Vec<Suggestion> = Vec::new();
        let mut looked_at: Vec<Target> = Vec::new();
        let mut problem = None;
        for target in found {
            let mut may_ask = false;
            self.update_if_changed(&mut |plan| {
                may_ask = plan.may_ask();
                if may_ask {
                    plan.asked();
                }
                Ok(())
            })
            .await?;
            if !may_ask {
                break;
            }
            let id = match target {
                Target::Goal(id) => id.to_string(),
                Target::Event(id) => id.to_string(),
                Target::Task(id) => id.to_string(),
            };
            // One that can't be prepared for, or that the model has nothing useful to say about,
            // isn't worth another try. No connection is.
            match self.ask(&models, &facts, &id).await {
                Ok(suggestions) => new.extend(suggestions),
                Err(err) if err.is::<suggest::NoAnswer>() => {
                    problem = Some(anyhow!(Unreachable(err)));
                    break;
                }
                Err(err) => tracing::info!("nothing to suggest for something new: {err:#}"),
            }
            looked_at.push(target);
        }
        // Asking takes a while, and the user may have changed something.
        let facts = self.facts().await?;
        let mut detail = None;
        let plan = self
            .update_if_changed(&mut |plan| {
                looked_at.iter().for_each(|target| plan.know(*target));
                if !new.is_empty() {
                    detail = facts.renew(plan, &new);
                }
                Ok(())
            })
            .await?;
        self.record_own(&plan, detail).await;
        problem.map_or(Ok(Asked::Everything), Err)
    }

    /// Like `update`, but says that the plan changed only if it did. Rounds follow from that, so
    /// they'd never end otherwise.
    async fn update_if_changed(&self, edit: &mut (dyn FnMut(&mut Plan) -> Result<()> + Send)) -> Result<Plan> {
        let mut is_same = true;
        let plan = self
            .plans
            .update(self.clock.now(), &mut |plan| {
                let before = plan.clone();
                edit(plan)?;
                is_same = before.blocks() == plan.blocks()
                    && before.proposals() == plan.proposals()
                    && before.review().problem == plan.review().problem
                    && before.review().night == plan.review().night;
                Ok(())
            })
            .await?;
        if !is_same {
            self.events.publish(DomainEvent::PlanChanged);
            self.changed.notify_one();
        }
        Ok(plan)
    }

    async fn record_own(&self, plan: &Plan, detail: Option<String>) {
        if let Some(detail) = detail {
            let id = plan.open().map(|open| open.id.to_string());
            // Nobody asked for this one.
            self.record("propose_plan", json!({ "plan": id, "by_herself": true }), &detail)
                .await;
        }
    }
}
