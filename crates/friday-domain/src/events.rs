//! **Domain events**: facts about what just changed, published after it's saved so that
//! clients can keep up. Each carries the new state.

use crate::conversations::{Conversation, ConversationId};
use crate::integrations::Integration;
use crate::schedule::{CalendarEvent, Routine};
use crate::work::{Goal, Task};

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    ConversationStarted(Conversation),
    /// By the user or the model.
    ConversationRenamed(Conversation),
    ConversationArchived(Conversation),
    ConversationUnarchived(Conversation),
    /// Nothing is left of it but its id.
    ConversationDeleted(ConversationId),
    TurnRecorded(Conversation),
    GoalSaved(Goal),
    TaskSaved(Task),
    /// Several tasks are new or different: an account's, or those in a plan that the user
    /// answered. One event for all of them.
    TasksChanged,
    /// The same, for the events in its calendars.
    EventsImported,
    EventSaved(CalendarEvent),
    RoutineSaved(Routine),
    SettingsChanged,
    /// One was made, or couldn't be.
    BackupsChanged,
    /// How the copy in the cloud is doing.
    CloudChanged,
    /// One was paired, revoked, came or went, or remote access changed.
    DevicesChanged,
    /// Its blocks, or what's proposed.
    PlanChanged,
    /// Connected, disconnected, refreshed or failing, with how many tools it offers now.
    IntegrationChanged {
        integration: Integration,
        tools: usize,
    },
}
