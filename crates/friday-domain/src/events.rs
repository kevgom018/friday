//! **Domain events**: facts about what just changed, published after it's saved so that
//! clients can keep up. Each carries the new state.

use crate::conversations::Conversation;
use crate::schedule::{CalendarEvent, Routine};
use crate::work::{Goal, Task};

#[derive(Debug, Clone, PartialEq)]
pub enum DomainEvent {
    ConversationStarted(Conversation),
    ConversationRenamed(Conversation),
    ConversationArchived(Conversation),
    ConversationUnarchived(Conversation),
    TurnRecorded(Conversation),
    GoalSaved(Goal),
    TaskSaved(Task),
    EventSaved(CalendarEvent),
    RoutineSaved(Routine),
    SettingsChanged,
}
