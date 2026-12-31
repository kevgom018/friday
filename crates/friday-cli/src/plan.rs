//! The plan: when Friday means the user to work on what, and their answers to it.

use anyhow::{Context, Result, bail};
use chrono::DateTime;
use friday_protocol::{
    Block, BlockStatus, ClientMessage, DaemonMessage, Plan, PlanChange, PlanLimits, Proposal, Suggestion, TimeRange,
};

use crate::args::{PlanCalendarCommand, PlanCommand, PlanVersion};
use crate::integrations;
use crate::leftovers;
use crate::link::{Link, Place, unexpected};
use crate::records::duration;
use crate::render::{dim, local_time, short};

pub async fn plan(place: &Place, command: Option<PlanCommand>) -> Result<()> {
    let mut link = Link::open(place).await?;
    let request = match command {
        None => ClientMessage::GetPlan { from: None, days: None },
        Some(PlanCommand::Make { daily, buffer }) => ClientMessage::MakePlan(PlanLimits {
            daily_minutes: daily,
            buffer_hours: buffer,
        }),
        Some(PlanCommand::Prepare { item }) => ClientMessage::Prepare { item },
        Some(PlanCommand::Task {
            task,
            title,
            minutes,
            leave_out: _,
        }) => {
            let open = proposed(&mut link).await?;
            ClientMessage::EditSuggestion {
                plan: open.id,
                version: open.version,
                task,
                title,
                minutes,
            }
        }
        Some(PlanCommand::Edit {
            block,
            start,
            minutes,
            leave_out: _,
        }) => {
            let open = proposed(&mut link).await?;
            ClientMessage::EditPlan {
                plan: open.id,
                version: open.version,
                block,
                start,
                minutes,
            }
        }
        Some(PlanCommand::Approve {
            plan: PlanVersion { plan, version },
        }) => ClientMessage::ApprovePlan { plan, version },
        Some(PlanCommand::Decline {
            plan: PlanVersion { plan, version },
        }) => ClientMessage::DeclinePlan { plan, version },
        Some(PlanCommand::Undo) => ClientMessage::UndoPlan,
        Some(PlanCommand::Calendar(PlanCalendarCommand::On { saved })) => {
            if !saved {
                integrations::sign_in_to_copy_plan(place).await?;
            }
            ClientMessage::SetPlanCalendar { on: true }
        }
        Some(PlanCommand::Calendar(PlanCalendarCommand::CleanUp)) => return leftovers::clean_up(&mut link).await,
        Some(PlanCommand::Calendar(PlanCalendarCommand::Off)) => ClientMessage::SetPlanCalendar { on: false },
        Some(PlanCommand::Block { block, status }) => ClientMessage::SetBlock { block, status },
        Some(PlanCommand::Move { block, start, minutes }) => ClientMessage::MoveBlock { block, start, minutes },
    };
    match link.request(request).await? {
        DaemonMessage::Plan { plan } => {
            print!("{}", text(&plan));
            Ok(())
        }
        DaemonMessage::Conflict { with, free } => bail!("{}", conflict(&with, &free)),
        other => unexpected(other),
    }
}

async fn proposed(link: &mut Link) -> Result<Proposal> {
    let now = ClientMessage::GetPlan { from: None, days: None };
    let DaemonMessage::Plan { plan } = link.request(now).await? else {
        bail!("fridayd didn't answer with the plan");
    };
    plan.proposal
        .context("there's no proposed plan; make one with `friday plan make`")
}

fn conflict(with: &[String], free: &[TimeRange]) -> String {
    let mut text = format!("That time is taken by {}, so nothing changed.", with.join(" and "));
    if free.is_empty() {
        text += " No other time was found.";
    } else {
        text += " These are free:";
        for range in free {
            text += &format!(
                "\n  {}   {}",
                when(range),
                dim(&format!("--start {}", local(&range.start)))
            );
        }
    }
    text
}

/// Without the offset, as the user would type it.
fn local(time: &str) -> &str {
    time.get(..16).unwrap_or(time)
}

/// `Mon 2027-01-11  16:00–17:30`
pub fn when(range: &TimeRange) -> String {
    let day = DateTime::parse_from_str(&range.start, "%Y-%m-%dT%H:%M%:z");
    let day = day.map(|start| start.format("%a %Y-%m-%d").to_string());
    let time = |text: &str| text.get(11..16).unwrap_or_default().to_string();
    format!(
        "{}  {}–{}",
        day.unwrap_or_else(|_| range.start.clone()),
        time(&range.start),
        time(&range.end)
    )
}

fn text(plan: &Plan) -> String {
    let mut lines = Vec::new();
    if !plan.blocks.is_empty() {
        lines.push(dim("Planned"));
        lines.extend(plan.blocks.iter().map(block_line));
    }
    match &plan.proposal {
        Some(proposal) => proposal_lines(proposal, &mut lines),
        None if plan.blocks.is_empty() => {
            lines.push("Nothing is planned. `friday plan make` proposes when to do your tasks.".into());
        }
        None => {}
    }
    if plan.without_estimate > 0 {
        lines.push(dim(&format!(
            "{} without an estimate, which can't be planned: `friday task edit <id> --minutes 90`",
            match plan.without_estimate {
                1 => "1 task is".to_string(),
                tasks => format!("{tasks} tasks are"),
            }
        )));
    }
    if let Some(calendar) = &plan.calendar {
        let synced = calendar.synced_at.as_deref().map(local_time);
        lines.push(match (&calendar.problem, synced) {
            (Some(problem), _) => format!("Google Calendar: {problem}"),
            (None, Some(at)) => dim(&format!("In Google Calendar too, as of {at}.")),
            (None, None) => dim("Friday is about to copy this to Google Calendar."),
        });
        lines.extend(leftovers::notice(calendar));
    }
    lines.join("\n") + "\n"
}

fn block_line(block: &Block) -> String {
    let range = TimeRange {
        start: block.start.clone(),
        end: block.end.clone(),
    };
    let status = match block.status {
        BlockStatus::Planned => "",
        BlockStatus::Done => " [done]",
        BlockStatus::Missed => " [missed]",
        BlockStatus::Skipped => " [skipped]",
        BlockStatus::Dropped => " [not needed]",
    };
    let chosen = if block.chosen {
        dim("  your time")
    } else {
        String::new()
    };
    let written = if block.in_calendar {
        dim("  in Google Calendar")
    } else {
        String::new()
    };
    format!(
        "{}  {}  {}{status}{chosen}{written}",
        short(&block.id),
        when(&range),
        block.title
    )
}

fn change_line(change: &PlanChange) -> String {
    let (id, title) = (short(&change.block), &change.title);
    match (&change.from, &change.to) {
        (None, Some(to)) => format!("{id}  {}  {title}", when(to)),
        (Some(from), Some(to)) => format!(
            "{id}  {}  {title}  {}",
            when(to),
            dim(&format!("moved from {}", when(from)))
        ),
        (Some(from), None) => format!("{id}  {}  {title} [taken out]", when(from)),
        (None, None) => format!("{id}  {title}"),
    }
}

fn suggestion_line(suggestion: &Suggestion) -> String {
    let what = match (&suggestion.serves, suggestion.is_new) {
        (Some(serves), _) => format!("new task for {serves}"),
        (None, true) => "new task".into(),
        (None, false) => "estimate".into(),
    };
    format!(
        "{}  {}  {}  {}",
        short(&suggestion.task_id),
        duration(suggestion.minutes),
        suggestion.title,
        dim(&what)
    )
}

fn proposal_lines(proposal: &Proposal, lines: &mut Vec<String>) {
    lines.push(dim("Proposed (nothing happens until you approve it)"));
    lines.extend(proposal.suggestions.iter().map(suggestion_line));
    if !proposal.suggestions.is_empty() {
        lines.push(dim(
            "  change one with: friday plan task <id> --minutes N, --title T or --leave-out",
        ));
    }
    lines.extend(proposal.changes.iter().map(change_line));
    for short in &proposal.short {
        lines.push(format!(
            "There's no time for {} of {} before its deadline.",
            duration(short.minutes),
            short.title
        ));
    }
    if !proposal.short.is_empty() {
        if !proposal.ways_out.is_empty() {
            lines.push("Any of these makes everything fit, for this plan only:".into());
        }
        lines.extend(proposal.ways_out.iter().map(way_out));
        lines.push(dim("  or lower an estimate: friday task edit <id> --minutes N"));
    }
    for later in &proposal.later {
        lines.push(format!("{}: preparing begins on {}.", later.title, later.from));
    }
    for title in &proposal.overdue {
        lines.push(format!("{title}: its deadline has passed, so it isn't planned."));
    }
    let code = format!("{}-{}", short(&proposal.id), proposal.version);
    lines.push(format!(
        "friday plan approve {code}   {}",
        dim(&format!("or decline {code}"))
    ));
}

fn way_out(limits: &PlanLimits) -> String {
    let mut command = "  friday plan make".to_string();
    let mut meaning = Vec::new();
    if let Some(minutes) = limits.daily_minutes {
        command += &format!(" --daily {minutes}");
        meaning.push(format!("work up to {} a day", duration(minutes)));
    }
    if let Some(hours) = limits.buffer_hours {
        command += &format!(" --buffer {hours}");
        meaning.push(match hours {
            0 => "finish right at the deadline".to_string(),
            hours => format!("finish {hours} h before the deadline"),
        });
    }
    format!("{command}   {}", dim(&meaning.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortage_is_shown_with_what_would_help() {
        let range = |start: &str, end: &str| TimeRange {
            start: start.into(),
            end: end.into(),
        };
        let proposal = Proposal {
            id: "ab12cd34-0000".into(),
            version: 2,
            suggestions: vec![Suggestion {
                task_id: "cd34ef56-0000".into(),
                title: "Review".into(),
                minutes: 150,
                is_new: true,
                serves: Some("Calculus exam".into()),
            }],
            changes: vec![PlanChange {
                block: "ef56ab78-0000".into(),
                task_id: "t".into(),
                title: "Review".into(),
                from: None,
                to: Some(range("2027-01-11T16:00-04:00", "2027-01-11T17:30-04:00")),
            }],
            short: vec![friday_protocol::Shortage {
                task_id: "t".into(),
                title: "Review".into(),
                minutes: 60,
            }],
            ways_out: vec![PlanLimits {
                daily_minutes: Some(210),
                buffer_hours: None,
            }],
            later: vec![],
            overdue: vec![],
            limits: PlanLimits::default(),
            created_at: String::new(),
        };
        let plan = Plan {
            proposal: Some(proposal),
            ..Default::default()
        };
        let text = text(&plan);
        for expected in [
            "cd34ef56  2 h 30 min  Review",
            "new task for Calculus exam",
            "Mon 2027-01-11  16:00–17:30  Review",
            "no time for 1 h of Review",
            "friday plan make --daily 210",
            "friday plan approve ab12cd34-2",
        ] {
            assert!(text.contains(expected), "{expected} in:\n{text}");
        }
    }
}
