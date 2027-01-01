//! Turns what happens inside Friday into protocol events. This is the only place that knows
//! both vocabularies.

use std::sync::Arc;

use friday_application::ports::EventPublisher;
use friday_domain::events::DomainEvent;
use friday_protocol::{Event, WorkItem};
use tokio::sync::{Notify, broadcast};

use crate::convert::{self, summary};

/// Sends events to every subscriber.
pub struct Broadcast {
    pub sender: broadcast::Sender<Event>,
    /// Told when something happened that the plan may have to follow.
    pub review: Arc<Notify>,
}

impl EventPublisher for Broadcast {
    fn publish(&self, event: DomainEvent) {
        // What the user changes themselves waits for the night, or for them to ask.
        if matches!(
            event,
            DomainEvent::PlanChanged
                | DomainEvent::TasksChanged
                | DomainEvent::EventsImported
                | DomainEvent::SettingsChanged
        ) {
            self.review.notify_one();
        }
        let event = match event {
            DomainEvent::ConversationStarted(conversation)
            | DomainEvent::ConversationRenamed(conversation)
            | DomainEvent::ConversationArchived(conversation)
            | DomainEvent::ConversationUnarchived(conversation)
            | DomainEvent::TurnRecorded(conversation) => Event::ConversationUpdated {
                conversation: summary(&conversation),
            },
            DomainEvent::ConversationDeleted(id) => Event::ConversationDeleted {
                conversation: id.to_string(),
            },
            DomainEvent::GoalSaved(goal) => Event::WorkUpdated {
                item: WorkItem::Goal,
                id: goal.id.to_string(),
                title: goal.title.to_string(),
                status: goal.status.to_string(),
            },
            DomainEvent::TaskSaved(task) => Event::WorkUpdated {
                item: WorkItem::Task,
                id: task.id.to_string(),
                title: task.title.to_string(),
                status: task.status.to_string(),
            },
            DomainEvent::TasksChanged => Event::WorkImported,
            DomainEvent::EventsImported | DomainEvent::EventSaved(_) | DomainEvent::RoutineSaved(_) => {
                Event::ScheduleUpdated
            }
            DomainEvent::PlanChanged => Event::PlanUpdated,
            DomainEvent::SettingsChanged => Event::SettingsUpdated,
            DomainEvent::BackupsChanged => Event::BackupsUpdated,
            DomainEvent::CloudChanged => Event::CloudUpdated,
            DomainEvent::DevicesChanged => Event::DevicesUpdated,
            DomainEvent::IntegrationChanged { integration, tools } => Event::IntegrationUpdated {
                integration: convert::integration(&integration, tools),
            },
        };
        // An error only means nobody is subscribed.
        let _ = self.sender.send(event);
    }
}
