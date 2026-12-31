//! The work board, the schedule and the audit log.

use std::collections::HashMap;

use anyhow::Result;
use friday_protocol::{
    AuditEntry, AuditOutcome, CalendarEvent, ClientMessage, DaemonMessage, EventStatus, Goal, GoalChanges, GoalStatus,
    Routine, Task, TaskChanges, TaskStatus,
};

use crate::args::{Busy, GoalCommand, GoalFields, TaskCommand, TaskFields};
use crate::link::{Link, Place, unexpected};
use crate::render::{dim, local_time, short};

pub async fn board(place: &Place, include_closed: bool) -> Result<()> {
    let list = ClientMessage::ListWork { include_closed };
    match Link::open(place).await?.request(list).await? {
        DaemonMessage::Work { goals, tasks } => {
            if goals.is_empty() && tasks.is_empty() {
                println!("The board is empty. Add something with `friday task add`, or tell Friday about it.");
                return Ok(());
            }
            let titles: HashMap<_, _> = goals.iter().map(|goal| (&goal.id, &goal.title)).collect();
            if !goals.is_empty() {
                println!("{}", dim("Goals"));
            }
            for goal in &goals {
                println!("{}", goal_line(goal));
            }
            if !tasks.is_empty() {
                println!("{}", dim("Tasks"));
            }
            for task in &tasks {
                let toward = task.goal_id.as_ref().and_then(|id| titles.get(id));
                println!("{}", task_line(task, toward.map(|title| title.as_str())));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn goal(place: &Place, command: GoalCommand) -> Result<()> {
    let (id, title, fields) = match command {
        GoalCommand::Add { title, fields } => (None, Some(title), fields),
        GoalCommand::Edit { goal, title, fields } => (Some(goal), title, fields),
    };
    let GoalFields {
        status,
        priority,
        target,
        notes,
    } = fields;
    let save = ClientMessage::SaveGoal(GoalChanges {
        id,
        title,
        notes,
        status,
        priority,
        target_date: target,
    });
    match Link::open(place).await?.request(save).await? {
        DaemonMessage::Goal { goal } => {
            println!("{}", goal_line(&goal));
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn task(place: &Place, command: TaskCommand) -> Result<()> {
    let (id, title, fields) = match command {
        TaskCommand::Add { title, fields } => (None, Some(title), fields),
        TaskCommand::Edit { task, title, fields } => (Some(task), title, fields),
    };
    let TaskFields {
        status,
        priority,
        due,
        minutes,
        goal,
        notes,
    } = fields;
    let save = ClientMessage::SaveTask(TaskChanges {
        id,
        title,
        notes,
        status,
        priority,
        due,
        estimate_minutes: minutes,
        goal_id: goal,
    });
    match Link::open(place).await?.request(save).await? {
        DaemonMessage::Task { task } => {
            println!("{}", task_line(&task, None));
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn schedule(place: &Place, from: Option<String>, days: u32, include_cancelled: bool) -> Result<()> {
    let list = ClientMessage::ListSchedule {
        from,
        days: Some(days),
        include_cancelled,
    };
    match Link::open(place).await?.request(list).await? {
        DaemonMessage::Schedule { events, routines } => {
            if events.is_empty() {
                println!("No events in these {days} days.");
            }
            for event in &events {
                println!("{}", event_line(event));
            }
            if !routines.is_empty() {
                println!("{}", dim("Every week"));
            }
            for routine in &routines {
                println!("{}", routine_line(routine));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn set_busy(place: &Place, event: String, busy: Busy) -> Result<()> {
    let busy = match busy {
        Busy::Yes => Some(true),
        Busy::No => Some(false),
        Busy::Auto => None,
    };
    let set = ClientMessage::SetEventBusy { event, busy };
    match Link::open(place).await?.request(set).await? {
        DaemonMessage::CalendarEvent { event } => {
            println!("{}", event_line(&event));
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn audit(place: &Place, list: ClientMessage) -> Result<()> {
    match Link::open(place).await?.request(list).await? {
        DaemonMessage::Audit { items } => {
            if items.is_empty() {
                println!("Nothing here. Friday's tool calls are recorded as she makes them.");
            }
            for entry in &items {
                print_audit_entry(entry);
            }
            if let Some(last) = items.last() {
                println!("{}", dim(&format!("Older entries: add --before {}", last.id)));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

fn goal_line(goal: &Goal) -> String {
    let status = match goal.status {
        GoalStatus::Active => "active",
        GoalStatus::Paused => "paused",
        GoalStatus::Done => "done",
        GoalStatus::Dropped => "dropped",
    };
    let mut details = Vec::new();
    details.extend(priority(goal.priority).map(str::to_string));
    details.extend(goal.target_date.as_ref().map(|date| format!("by {date}")));
    line(&goal.id, status, &goal.title, &details)
}

fn task_line(task: &Task, goal: Option<&str>) -> String {
    let status = match task.status {
        TaskStatus::Todo => "to do",
        TaskStatus::InProgress => "in progress",
        TaskStatus::Paused => "paused",
        TaskStatus::Done => "done",
        TaskStatus::Dropped => "dropped",
    };
    let mut details = Vec::new();
    details.extend(priority(task.priority).map(str::to_string));
    details.extend(task.due.as_ref().map(|due| format!("due {}", due.replace('T', " "))));
    details.extend(task.estimate_minutes.map(duration));
    details.extend(goal.map(|title| format!("for {title}")));
    if let Some(imported) = &task.imported {
        details.push(format!("from {}", task.source));
        details.extend(imported.submitted.then(|| "handed in".to_string()));
        details.extend(imported.gone.then(|| format!("no longer in {}", task.source)));
        details.extend(imported.link.clone());
    }
    line(&task.id, status, &task.title, &details)
}

fn line(id: &str, status: &str, title: &str, details: &[String]) -> String {
    let details = match details {
        [] => String::new(),
        details => format!("  {}", dim(&details.join(", "))),
    };
    format!("{}  {status:<11}  {title}{details}", short(id))
}

/// Normal priority isn't worth saying.
fn priority(priority: u8) -> Option<&'static str> {
    match priority {
        1 => Some("high priority"),
        3 => Some("low priority"),
        _ => None,
    }
}

pub fn duration(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes} min"),
        (hours, 0) => format!("{hours} h"),
        (hours, minutes) => format!("{hours} h {minutes} min"),
    }
}

/// Times arrive as local time with an offset, such as `2027-01-15T09:00-04:00`.
fn event_line(event: &CalendarEvent) -> String {
    let day_and_time = |text: &str| -> (String, String) {
        let day = text.get(..10).unwrap_or(text).to_string();
        (day, text.get(11..16).unwrap_or_default().to_string())
    };
    let (day, start) = day_and_time(&event.start);
    let (last_day, end) = day_and_time(&event.end);
    let time = match (event.all_day, day == last_day) {
        (true, _) => "all day".to_string(),
        (false, true) => format!("{start}–{end}"),
        (false, false) => format!("{start} → {last_day} {end}"),
    };
    let place = event
        .location
        .as_ref()
        .map(|place| format!("  {}", dim(place)))
        .unwrap_or_default();
    let cancelled = match event.status {
        EventStatus::Cancelled => " [cancelled]",
        EventStatus::Confirmed => "",
    };
    let (mut from, mut gone) = (String::new(), String::new());
    if let Some(imported) = &event.imported {
        from = format!("  {}", dim(&format!("from {}", event.source)));
        if imported.gone {
            gone = format!(" [no longer in {}]", event.source);
        }
    }
    let free = if event.busy {
        String::new()
    } else {
        format!("  {}", dim("free"))
    };
    format!(
        "{}  {day}  {time:<11}  {}{cancelled}{gone}{free}{place}{from}",
        short(&event.id),
        event.title
    )
}

fn routine_line(routine: &Routine) -> String {
    format!(
        "{}–{}  {}  {}",
        routine.start_time,
        routine.end_time,
        routine.title,
        dim(&routine.days.join(" "))
    )
}

fn print_audit_entry(entry: &AuditEntry) {
    let outcome = match entry.outcome {
        AuditOutcome::Ok => "ok",
        AuditOutcome::Error => "error",
        AuditOutcome::Declined => "declined",
        AuditOutcome::UnknownTool => "unknown tool",
    };
    println!(
        "{:>5}  {}  {outcome:<12}  {} {}",
        entry.id,
        dim(&local_time(&entry.at)),
        entry.tool,
        entry.input
    );
    if let (AuditOutcome::Error, Some(detail)) = (entry.outcome, &entry.detail) {
        println!("{}", dim(&format!("       {detail}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration(45), "45 min");
        assert_eq!(duration(120), "2 h");
        assert_eq!(duration(90), "1 h 30 min");
    }
}
