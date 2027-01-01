//! `status`, `daemon start` and `watch`.

use anyhow::Result;
use friday_infrastructure::launch::{self, Launch};
use friday_protocol::{AssistantState, ClientMessage, DaemonMessage, Event, KeySource, WorkItem};

use crate::link::{Link, Place, expect_ok, unexpected};
use crate::render::{dim, local_time, short, stands_in};
use crate::{backups, cloud, devices, integrations};

pub async fn status(place: &Place) -> Result<()> {
    let Some(mut daemon) = Link::daemon(&place.socket).await? else {
        println!("fridayd is not running (socket: {})", place.socket.display());
        return Ok(());
    };
    match daemon.request(ClientMessage::Status).await? {
        DaemonMessage::Status {
            state,
            problem,
            provider,
            model,
            used_up,
            unreachable,
            version,
            protocol,
            search_key,
            planning,
            backup,
            cloud,
            remote,
            ..
        } => {
            println!("fridayd {version} is running ({provider} / {model}, protocol {protocol})");
            match state {
                AssistantState::Ready => {}
                AssistantState::Loading => println!("Loading the model provider…"),
                AssistantState::NeedsSetup => println!("Friday can't answer yet: {}", problem.unwrap_or_default()),
            }
            if let Some(usual) = &unreachable {
                println!("note        {}; Friday keeps trying {usual}", stands_in(&model, usual));
            }
            for gone in &used_up {
                println!(
                    "{} is used up for today, until {}.",
                    gone.model,
                    local_time(&gone.until)
                );
            }
            if search_key == Some(KeySource::None) {
                println!("Web search has no key: get a free one at app.tavily.com, then `friday auth set tavily`.");
            }
            if let Some(planning) = planning {
                if let Some(at) = &planning.reviewed_at {
                    println!("Last looked at your plan on {}.", local_time(at));
                }
                if let Some(problem) = &planning.problem {
                    println!("Planning: {problem}");
                }
            }
            if let Some(backup) = &backup {
                println!("{}", backups::status_line(backup));
            }
            if let Some(cloud) = &cloud {
                println!("{}", cloud::status_line(cloud));
            }
            if let Some(remote) = &remote {
                println!("{}", devices::status_line(remote));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn start(place: &Place) -> Result<()> {
    if Link::daemon(&place.socket).await?.is_some() {
        println!("fridayd is already running.");
        return Ok(());
    }
    let launch = Launch {
        config: place.config.clone(),
        socket: place.socket_given.then(|| place.socket.clone()),
    };
    tokio::task::spawn_blocking(move || launch::start(&launch)).await??;
    status(place).await
}

pub async fn watch(place: &Place) -> Result<()> {
    let mut daemon = Link::running(place).await?;
    expect_ok(&mut daemon, ClientMessage::Subscribe).await?;
    println!("{}", dim("Watching. Ctrl-C to leave."));
    loop {
        if let DaemonMessage::Event { event } = daemon.next().await?
            && let Some(line) = describe(&event)
        {
            println!("{line}");
        }
    }
}

/// `None` for events that only repeat what another one says.
fn describe(event: &Event) -> Option<String> {
    let said = |conversation: &str, what: String| format!("{}  {what}", dim(short(conversation)));
    Some(match event {
        Event::TurnStarted {
            conversation,
            text,
            source,
        } => said(conversation, format!("you ({source})> {text}")),
        Event::Text { conversation, text } => said(conversation, format!("friday> {text}")),
        Event::StandIn {
            conversation,
            model,
            instead_of,
        } => said(conversation, dim(&stands_in(model, instead_of))),
        Event::ToolStarted {
            conversation,
            name,
            input,
        } => said(conversation, dim(&format!("· {name} {input}"))),
        Event::ToolFinished {
            conversation,
            name,
            ok: false,
        } => said(conversation, dim(&format!("· {name} failed"))),
        Event::ConfirmRequested { approval } => said(
            &approval.conversation,
            format!(
                "may I run `{}` with {}? {}friday approve {id} (or decline {id})",
                approval.tool,
                approval.input,
                approval
                    .reason
                    .as_ref()
                    .map(|why| format!("{why} "))
                    .unwrap_or_default(),
                id = short(&approval.id)
            ),
        ),
        Event::ApprovalResolved {
            conversation,
            approved,
            by,
            ..
        } => {
            let answer = match approved {
                Some(true) => "approved",
                Some(false) => "declined",
                None => "no longer needed",
            };
            let by = by.as_ref().map(|by| format!(" ({by})")).unwrap_or_default();
            said(conversation, format!("{answer}{by}"))
        }
        Event::TurnFinished {
            conversation,
            stopped: true,
            ..
        } => said(conversation, "stopped; nothing was saved".into()),
        Event::TurnFinished {
            conversation,
            error: Some(error),
            ..
        } => said(conversation, format!("failed: {error}")),
        Event::WorkUpdated {
            item,
            id,
            title,
            status,
        } => {
            let item = match item {
                WorkItem::Goal => "goal",
                WorkItem::Task => "task",
            };
            said(id, format!("{item} saved: {title} ({})", status.replace('_', " ")))
        }
        Event::ConversationDeleted { conversation } => said(conversation, "deleted".into()),
        Event::WorkImported => "Tasks from your accounts changed.".into(),
        Event::ScheduleUpdated => "The schedule changed.".into(),
        Event::PlanUpdated => "The plan changed; see `friday plan`.".into(),
        Event::DevicesUpdated => "Devices changed; see `friday devices`.".into(),
        Event::BackupsUpdated => "Backups changed; see `friday backup list`.".into(),
        Event::CloudUpdated => "The cloud copy has news; see `friday cloud`.".into(),
        Event::SettingsUpdated => "The settings changed.".into(),
        Event::IntegrationUpdated { integration } => integrations::line(integration),
        Event::StatusUpdated { state } => match state {
            AssistantState::Loading => "Loading the model provider…".into(),
            AssistantState::Ready => "Friday is ready.".into(),
            AssistantState::NeedsSetup => "Friday can't answer yet; see `friday status`.".into(),
        },
        Event::Lagged { missed } => format!("Missed {missed} events."),
        Event::TextDelta { .. }
        | Event::ToolFinished { .. }
        | Event::TurnFinished { .. }
        | Event::ConversationUpdated { .. } => return None,
    })
}
