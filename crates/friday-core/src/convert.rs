//! Between the wire format and the domain model. Text from a client or the model becomes
//! value objects here, so a bad date or priority is refused before any use case runs.

pub mod backups;
pub mod cloud;
pub mod devices;
pub mod plan;

use anyhow::Result;
use friday_application::integrations::{IntegrationView, MailAccountView};
use friday_application::planning::PlanService;
use friday_application::ports;
use friday_application::schedule::ScheduleService;
use friday_application::time::{parse_local_datetime, to_local};
use friday_application::work::WorkService;
use friday_domain::audit as domain_audit;
use friday_domain::conversations::{Conversation, PrivateSources, StoredMessage};
use friday_domain::integrations::{self as domain_integrations, Integration as DomainIntegration};
use friday_domain::messages::{ContentBlock, Role, is_runtime_context};
use friday_domain::models::UsedUp;
use friday_domain::schedule::{self as domain_schedule, Availability, ClockTime, Weekdays};
use friday_domain::settings as domain_settings;
use friday_domain::web::WebAddress;
use friday_domain::work::{self as domain_work, DueDate, Estimate, Priority, TargetDate};
use friday_domain::{Change, Title};
use friday_protocol::{
    AccountCalendar, Approval, AuditEntry, AuditOutcome, CalendarEvent, CalendarEventChanges, ChosenMailAccount,
    ConversationSummary, EventStatus, Goal, GoalChanges, GoalStatus, ImportedDetails, Integration, IntegrationState,
    KeyInfo, KeySource, KeyUse, MailAccount, Material, MaterialKind, Milestone, PlannerChanges, PlannerSettings,
    ProviderInfo, Routine, RoutineChanges, RoutineKind, Settings, SettingsChanges, Task, TaskChanges, TaskStatus,
    TranscriptItem, UsedUpModel,
};

/// Converts between a wire enum and the domain enum with the same variants. Each `match`
/// covers every variant, so adding one on either side won't compile until the other has it.
macro_rules! same_enum {
    ($wire:ident, $domain:path, $to_wire:ident, $to_domain:ident, [$($variant:ident),+]) => {
        pub fn $to_wire(value: $domain) -> $wire {
            use $domain as Domain;
            match value { $(Domain::$variant => $wire::$variant),+ }
        }
        pub fn $to_domain(value: $wire) -> $domain {
            use $domain as Domain;
            match value { $($wire::$variant => Domain::$variant),+ }
        }
    };
}

same_enum!(
    GoalStatus,
    domain_work::GoalStatus,
    goal_status,
    to_goal_status,
    [Active, Paused, Done, Dropped]
);
same_enum!(
    TaskStatus,
    domain_work::TaskStatus,
    task_status,
    to_task_status,
    [Todo, InProgress, Paused, Done, Dropped]
);
same_enum!(
    EventStatus,
    domain_schedule::EventStatus,
    event_status,
    to_event_status,
    [Confirmed, Cancelled]
);
same_enum!(
    RoutineKind,
    domain_schedule::RoutineKind,
    routine_kind,
    to_routine_kind,
    [Sleep, Class, Work, Exercise, Meal, Study, Other]
);

same_enum!(
    AuditOutcome,
    domain_audit::AuditOutcome,
    audit_outcome,
    to_audit_outcome,
    [Ok, Error, Declined, UnknownTool]
);

pub fn integration(integration: &DomainIntegration, tools: usize) -> Integration {
    use domain_integrations::IntegrationState as Domain;
    Integration {
        name: integration.name.to_string(),
        account: domain_integrations::Account::of(&integration.name).is_some(),
        state: match integration.state() {
            Domain::Disconnected => IntegrationState::Disconnected,
            Domain::Connected => IntegrationState::Connected,
            Domain::Failing => IntegrationState::Failing,
        },
        problem: integration.problem.clone(),
        last_refresh: integration.last_refresh.map(|at| at.to_string()),
        tools: tools as u32,
        calendars: integration.calendars.iter().map(account_calendar).collect(),
        held_back: (integration.held_back > 0).then_some(integration.held_back),
        mail_account: integration.mail_account.as_ref().map(|chosen| ChosenMailAccount {
            name: chosen.name.clone(),
            is_outlook: chosen.is_outlook,
        }),
    }
}

pub fn mail_account(view: &MailAccountView) -> MailAccount {
    let chosen = view.chosen.as_ref();
    MailAccount {
        id: view.account.id.clone(),
        name: view.account.name.clone(),
        chosen: chosen.is_some(),
        is_outlook: chosen.map_or(view.account.may_be_outlook, |chosen| chosen.is_outlook),
    }
}

fn account_calendar(calendar: &domain_integrations::AccountCalendar) -> AccountCalendar {
    AccountCalendar {
        id: calendar.id.clone(),
        name: calendar.name.clone(),
        chosen: calendar.chosen,
        busy_only: calendar.busy_only,
    }
}

pub fn integration_view(view: &IntegrationView) -> Integration {
    integration(&view.integration, view.tools)
}

pub fn key_source(source: ports::KeySource) -> KeySource {
    match source {
        ports::KeySource::Keychain => KeySource::Keychain,
        ports::KeySource::Environment => KeySource::Environment,
        ports::KeySource::None => KeySource::None,
    }
}

pub fn approval(approval: &friday_domain::approvals::Approval) -> Approval {
    Approval {
        id: approval.id.to_string(),
        conversation: approval.conversation.to_string(),
        tool: approval.tool.clone(),
        input: approval.input.clone(),
        reason: Some(approval.reason.clone()),
        requested_at: approval.requested_at.to_string(),
    }
}

pub fn audit_entry(entry: &domain_audit::AuditEntry) -> AuditEntry {
    let record = &entry.record;
    AuditEntry {
        id: entry.id,
        at: record.at.to_string(),
        conversation: record.conversation.map(|id| id.to_string()),
        tool: record.tool.clone(),
        input: record.input.clone(),
        outcome: audit_outcome(record.outcome),
        detail: record.detail().map(str::to_string),
        source: record.source.as_ref().map(ToString::to_string),
        answered_by: record.answered_by.as_ref().map(ToString::to_string),
    }
}

pub fn used_up(used_up: UsedUp) -> UsedUpModel {
    UsedUpModel {
        model: used_up.model,
        until: used_up.until.to_string(),
    }
}

/// Leaves out what clients have no business with: providers' addresses and variables.
pub fn settings(settings: &domain_settings::Settings, location: String, exists: bool) -> Settings {
    let assistant = &settings.assistant;
    Settings {
        location,
        exists,
        default_provider: settings.default_provider.clone(),
        private_provider: settings.private_provider.clone(),
        offline_provider: settings.offline_provider.clone(),
        providers: settings
            .providers
            .iter()
            .map(|(name, provider)| ProviderInfo {
                name: name.clone(),
                model: provider.model().to_string(),
                fallback_models: provider.fallback_models().map(<[String]>::to_vec),
                is_here: provider.is_here(),
            })
            .collect(),
        keys: settings
            .keys()
            .into_iter()
            .map(|(name, used_for)| KeyInfo {
                name,
                used_for: match used_for {
                    domain_settings::KeyUse::Model => KeyUse::Model,
                    domain_settings::KeyUse::Search => KeyUse::Search,
                },
            })
            .collect(),
        assistant_name: assistant.name.clone(),
        user_name: assistant.user_name.clone(),
        persona: assistant.persona.clone(),
        planner: planner(&settings.planner),
    }
}

fn planner(planner: &domain_settings::PlannerSettings) -> PlannerSettings {
    PlannerSettings {
        study_hours: planner.study_hours.clone(),
        days: planner.days.clone(),
        longest_block_minutes: planner.longest_block_minutes,
        shortest_block_minutes: planner.shortest_block_minutes,
        break_minutes: planner.break_minutes,
        daily_minutes: planner.daily_minutes,
        buffer_hours: planner.buffer_hours,
        suggest: planner.suggest,
    }
}

fn planner_changes(wire: PlannerChanges) -> domain_settings::PlannerChanges {
    domain_settings::PlannerChanges {
        study_hours: wire.study_hours,
        days: wire.days,
        longest_block_minutes: wire.longest_block_minutes,
        shortest_block_minutes: wire.shortest_block_minutes,
        break_minutes: wire.break_minutes,
        daily_minutes: wire.daily_minutes,
        buffer_hours: wire.buffer_hours,
        suggest: wire.suggest,
    }
}

pub fn settings_changes(wire: SettingsChanges) -> domain_settings::SettingsChanges {
    domain_settings::SettingsChanges {
        default_provider: wire.default_provider,
        private_provider: text_change(wire.private_provider),
        offline_provider: text_change(wire.offline_provider),
        models: wire.models,
        fallback_models: wire.fallback_models,
        assistant_name: wire.assistant_name,
        user_name: text_change(wire.user_name),
        persona: text_change(wire.persona),
        planner: wire.planner.map(planner_changes).unwrap_or_default(),
        ..Default::default()
    }
}

pub fn summary(conversation: &Conversation) -> ConversationSummary {
    ConversationSummary {
        id: conversation.id.to_string(),
        title: conversation.title.clone(),
        source: conversation.source.to_string(),
        created_at: conversation.created_at.to_string(),
        updated_at: conversation.updated_at.to_string(),
        archived: conversation.archived,
        message_count: conversation.message_count,
    }
}

/// Flattens stored messages into what a chat view shows.
/// `known_links` says which links in an answer can open without asking.
pub fn transcript(messages: &[StoredMessage], known_links: impl Fn(&str) -> Vec<WebAddress>) -> Vec<TranscriptItem> {
    let mut items = Vec::new();
    for stored in messages {
        let (seq, at) = (stored.seq, stored.created_at.to_string());
        for block in &stored.message.content {
            items.push(match (block, stored.message.role) {
                (ContentBlock::Text { text }, _) if is_runtime_context(text) => continue,
                (ContentBlock::Text { text }, Role::User) => TranscriptItem::User {
                    seq,
                    at: at.clone(),
                    text: text.clone(),
                },
                (ContentBlock::Text { text }, Role::Assistant) => TranscriptItem::Assistant {
                    seq,
                    at: at.clone(),
                    text: text.clone(),
                    known_links: known_links(text).iter().map(ToString::to_string).collect(),
                },
                (ContentBlock::ToolUse { id, name, input }, _) => TranscriptItem::ToolCall {
                    seq,
                    at: at.clone(),
                    id: id.clone(),
                    tool: name.clone(),
                    input: input.clone(),
                },
                (
                    ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        is_error,
                    },
                    _,
                ) => TranscriptItem::ToolResult {
                    seq,
                    at: at.clone(),
                    tool_use_id: tool_use_id.clone(),
                    output: content.clone(),
                    is_error: *is_error,
                },
                (ContentBlock::Opaque(_), _) => continue,
            });
        }
    }
    items
}

pub fn goal(goal: &domain_work::Goal) -> Goal {
    Goal {
        id: goal.id.to_string(),
        title: goal.title.to_string(),
        notes: goal.notes.clone(),
        status: goal_status(goal.status),
        priority: goal.priority.value(),
        target_date: goal.target_date.map(|date| date.to_string()),
        parent_id: goal.parent.map(|id| id.to_string()),
        created_at: goal.created_at.to_string(),
        updated_at: goal.updated_at.to_string(),
    }
}

fn material(page: &domain_work::Material) -> Material {
    Material {
        kind: match page.kind {
            domain_work::MaterialKind::Theory => MaterialKind::Theory,
            domain_work::MaterialKind::Practice => MaterialKind::Practice,
        },
        title: page.title.to_string(),
        link: page.address.to_string(),
        why: page.why.clone(),
    }
}

pub fn milestone(milestone: &domain_work::Milestone) -> Milestone {
    Milestone {
        title: milestone.title.to_string(),
        target_date: milestone.target_date.to_string(),
    }
}

pub fn task(task: &domain_work::Task) -> Task {
    Task {
        id: task.id.to_string(),
        title: task.title.to_string(),
        notes: task.notes.clone(),
        status: task_status(task.status),
        priority: task.priority.value(),
        due: task.due.map(|due| due.to_string()),
        estimate_minutes: task.estimate.map(Estimate::minutes),
        goal_id: task.goal.map(|id| id.to_string()),
        source: task.origin.source.clone(),
        external_id: task.origin.external_id.clone(),
        imported: task.origin.is_imported().then(|| ImportedDetails {
            description: task.details.description.clone(),
            link: task.details.link.clone(),
            submitted: task.details.submitted,
            gone: task.details.gone,
        }),
        material: task.material.iter().map(material).collect(),
        placed: task.place.is_some(),
        created_at: task.created_at.to_string(),
        updated_at: task.updated_at.to_string(),
    }
}

pub fn event(event: &domain_schedule::CalendarEvent) -> CalendarEvent {
    CalendarEvent {
        id: event.id.to_string(),
        title: event.title.to_string(),
        start: to_local(event.span.start()),
        end: to_local(event.span.end()),
        all_day: event.all_day,
        location: event.location.clone(),
        notes: event.notes.clone(),
        status: event_status(event.status),
        busy: event.availability() == Availability::Busy,
        busy_chosen: event.availability.is_some(),
        source: event.origin.source.clone(),
        external_id: event.origin.external_id.clone(),
        imported: event.origin.is_imported().then(|| ImportedDetails {
            description: event.details.description.clone(),
            link: event.details.link.clone(),
            submitted: false,
            gone: event.details.gone,
        }),
    }
}

pub fn routine(routine: &domain_schedule::Routine) -> Routine {
    Routine {
        id: routine.id.to_string(),
        title: routine.title.to_string(),
        kind: routine_kind(routine.kind),
        days: routine.days.as_slice().iter().map(|day| day.to_string()).collect(),
        start_time: routine.start.to_string(),
        end_time: routine.end.to_string(),
        active: routine.active,
        notes: routine.notes.clone(),
    }
}

/// Missing keeps, empty clears, anything else is parsed.
fn change<T>(text: Option<String>, parse: impl FnOnce(&str) -> Result<T>) -> Result<Change<T>> {
    Ok(match text {
        None => Change::Keep,
        Some(text) if text.trim().is_empty() => Change::Clear,
        Some(text) => Change::Set(parse(&text)?),
    })
}

pub fn text_change(text: Option<String>) -> Change<String> {
    match text.map(|text| text.trim().to_string()) {
        None => Change::Keep,
        Some(text) if text.is_empty() => Change::Clear,
        Some(text) => Change::Set(text),
    }
}

fn title(text: Option<String>) -> Result<Option<Title>> {
    text.map(|text| Title::new(&text)).transpose()
}

pub async fn save_goal(work: &WorkService, wire: GoalChanges, private: &PrivateSources) -> Result<Goal> {
    let id = match &wire.id {
        Some(id) => Some(work.resolve_goal(id).await?),
        None => None,
    };
    let parent = match wire.parent_id.as_deref() {
        None => Change::Keep,
        Some("") => Change::Clear,
        Some(parent) => Change::Set(work.resolve_goal(parent).await?),
    };
    let changes = domain_work::GoalChanges {
        title: title(wire.title)?,
        notes: text_change(wire.notes),
        status: wire.status.map(to_goal_status),
        priority: wire.priority.map(Priority::new).transpose()?,
        target_date: change(wire.target_date, TargetDate::parse)?,
        parent,
        private: private.clone(),
    };
    let saved = match id {
        Some(id) => work.edit_goal(id, changes).await?,
        None => work.create_goal(changes).await?,
    };
    Ok(goal(&saved))
}

pub async fn save_task(work: &WorkService, wire: TaskChanges, private: &PrivateSources) -> Result<Task> {
    let id = match &wire.id {
        Some(id) => Some(work.resolve_task(id).await?),
        None => None,
    };
    let changes = domain_work::TaskChanges {
        title: title(wire.title)?,
        notes: text_change(wire.notes),
        status: wire.status.map(to_task_status),
        priority: wire.priority.map(Priority::new).transpose()?,
        due: change(wire.due, DueDate::parse)?,
        estimate: match wire.estimate_minutes {
            None => Change::Keep,
            Some(minutes) => Estimate::from_minutes(minutes).map_or(Change::Clear, Change::Set),
        },
        goal: match wire.goal_id {
            None => Change::Keep,
            Some(id) if id.trim().is_empty() => Change::Clear,
            Some(id) => Change::Set(work.resolve_goal(&id).await?),
        },
        private: private.clone(),
    };
    let saved = match id {
        Some(id) => work.edit_task(id, changes).await?,
        None => work.create_task(changes).await?,
    };
    Ok(task(&saved))
}

/// With `plans`, an event isn't saved on top of something else: that fails with a `Conflict`.
pub async fn save_event(
    schedule: &ScheduleService,
    plans: Option<&PlanService>,
    wire: CalendarEventChanges,
    private: &PrivateSources,
) -> Result<CalendarEvent> {
    let id = match &wire.id {
        Some(id) => Some(schedule.resolve_event(id).await?),
        None => None,
    };
    let changes = domain_schedule::CalendarEventChanges {
        title: title(wire.title)?,
        start: wire.start.as_deref().map(parse_local_datetime).transpose()?,
        end: wire.end.as_deref().map(parse_local_datetime).transpose()?,
        all_day: wire.all_day,
        location: text_change(wire.location),
        notes: text_change(wire.notes),
        status: wire.status.map(to_event_status),
        availability: wire.busy.map_or(Change::Keep, |busy| Change::Set(availability(busy))),
        private: private.clone(),
    };
    if let Some(plans) = plans
        && let Some(event) = schedule.takes_time_anew(id, &changes).await?
    {
        plans.check_event(&event).await?;
    }
    let saved = match id {
        Some(id) => schedule.edit_event(id, changes).await?,
        None => schedule.create_event(changes).await?,
    };
    Ok(event(&saved))
}

fn availability(busy: bool) -> Availability {
    if busy { Availability::Busy } else { Availability::Free }
}

pub async fn set_event_busy(schedule: &ScheduleService, given: &str, busy: Option<bool>) -> Result<CalendarEvent> {
    let id = schedule.resolve_event(given).await?;
    let changes = domain_schedule::CalendarEventChanges {
        availability: busy.map_or(Change::Clear, |busy| Change::Set(availability(busy))),
        ..Default::default()
    };
    Ok(event(&schedule.edit_event(id, changes).await?))
}

pub async fn save_routine(
    schedule: &ScheduleService,
    wire: RoutineChanges,
    private: &PrivateSources,
) -> Result<Routine> {
    let id = match &wire.id {
        Some(id) => Some(schedule.resolve_routine(id).await?),
        None => None,
    };
    let changes = domain_schedule::RoutineChanges {
        title: title(wire.title)?,
        kind: wire.kind.map(to_routine_kind),
        days: wire.days.map(Weekdays::new).transpose()?,
        start: wire.start_time.as_deref().map(ClockTime::parse).transpose()?,
        end: wire.end_time.as_deref().map(ClockTime::parse).transpose()?,
        active: wire.active,
        notes: text_change(wire.notes),
        private: private.clone(),
    };
    let saved = match id {
        Some(id) => schedule.edit_routine(id, changes).await?,
        None => schedule.create_routine(changes).await?,
    };
    Ok(routine(&saved))
}

#[cfg(test)]
mod tests {
    use friday_domain::Timestamp;
    use friday_domain::messages::Message;
    use serde_json::json;

    use super::*;

    #[test]
    fn transcripts_hide_runtime_details() {
        let text = |text: &str| ContentBlock::Text { text: text.into() };
        let stored = |seq, message| StoredMessage {
            seq,
            message,
            provider: None,
            created_at: Timestamp::parse("2027-01-01T00:00:00Z").unwrap(),
        };
        let messages = vec![
            stored(
                0,
                Message::user(vec![text("<context>Local time: now</context>"), text("Time?")]),
            ),
            stored(
                1,
                Message::assistant(vec![
                    ContentBlock::Opaque(json!({"type": "thinking"})),
                    ContentBlock::ToolUse {
                        id: "t1".into(),
                        name: "get_current_time".into(),
                        input: json!({}),
                    },
                ]),
            ),
            stored(
                2,
                Message::user(vec![ContentBlock::ToolResult {
                    tool_use_id: "t1".into(),
                    content: "10:00".into(),
                    is_error: false,
                }]),
            ),
            stored(3, Message::assistant(vec![text("It's 10.")])),
        ];
        let items = transcript(&messages, |_| vec![]);
        assert_eq!(items.len(), 4);
        assert!(matches!(&items[0], TranscriptItem::User { text, .. } if text == "Time?"));
        assert!(matches!(&items[1], TranscriptItem::ToolCall { tool, .. } if tool == "get_current_time"));
        assert!(matches!(&items[2], TranscriptItem::ToolResult { output, .. } if output == "10:00"));
        assert!(matches!(&items[3], TranscriptItem::Assistant { text, .. } if text == "It's 10."));
    }
}
