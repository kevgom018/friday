//! What a paired device may do. Keys, accounts, settings, devices, backups and the cloud copy stay on the computer
//! that Friday runs on (docs/decisions/0042-paired-devices.md). Hiding a button isn't enough: whoever
//! has the phone can send anything, so it's refused here.
//!
//! Both lists name every message, without a `_` that would let new ones through. A new message
//! doesn't compile until someone has decided.

use friday_domain::ClientSource;
use friday_domain::devices::Device;
use friday_protocol::{ClientMessage, Event};
use tokio_util::sync::CancellationToken;

/// Who is at the other end of a connection.
#[derive(Clone)]
pub enum Caller {
    /// A program of the user's on this computer: the CLI or the app.
    Local,
    Device {
        source: ClientSource,
        /// Cancelled when its access is taken away.
        ended: CancellationToken,
    },
}

impl Caller {
    pub fn device(device: &Device, ended: CancellationToken) -> Self {
        Self::Device {
            source: device.name.source(),
            ended,
        }
    }

    pub fn is_device(&self) -> bool {
        matches!(self, Self::Device { .. })
    }

    /// Whether it's a device that may not be here any more.
    pub fn is_gone(&self) -> bool {
        matches!(self, Self::Device { ended, .. } if ended.is_cancelled())
    }

    pub fn may_send(&self, message: &ClientMessage) -> bool {
        !self.is_device() || device_may_send(message)
    }

    pub fn may_see(&self, event: &Event) -> bool {
        !self.is_device() || device_may_see(event)
    }

    /// How what it does is signed. A device can't choose: it's the name that the user gave it.
    pub fn signs(&self, claimed: String) -> ClientSource {
        match self {
            Self::Local => ClientSource::new(claimed),
            Self::Device { source, .. } => source.clone(),
        }
    }

    /// For messages in which clients don't say who they are.
    pub fn known(&self) -> Option<&ClientSource> {
        match self {
            Self::Local => None,
            Self::Device { source, .. } => Some(source),
        }
    }
}

fn device_may_send(message: &ClientMessage) -> bool {
    match message {
        // Chats and approvals.
        ClientMessage::Chat { .. }
        | ClientMessage::CancelTurn { .. }
        | ClientMessage::ListConversations { .. }
        | ClientMessage::GetConversation { .. }
        | ClientMessage::RenameConversation { .. }
        | ClientMessage::ArchiveConversation { .. }
        | ClientMessage::DeleteConversation { .. }
        | ClientMessage::ListApprovals
        | ClientMessage::AnswerApproval { .. }
        // The work board.
        | ClientMessage::ListWork { .. }
        | ClientMessage::SaveGoal(_)
        | ClientMessage::SaveTask(_)
        | ClientMessage::PlaceTask { .. }
        | ClientMessage::SortTasks { .. }
        | ClientMessage::SuggestMilestones { .. }
        | ClientMessage::SuggestSearches { .. }
        | ClientMessage::FindMaterial { .. }
        | ClientMessage::DropMaterial { .. }
        // The schedule and the plan.
        | ClientMessage::ListSchedule { .. }
        | ClientMessage::SetEventBusy { .. }
        | ClientMessage::GetPlan { .. }
        | ClientMessage::MakePlan(_)
        | ClientMessage::Prepare { .. }
        | ClientMessage::EditSuggestion { .. }
        | ClientMessage::EditPlan { .. }
        | ClientMessage::ApprovePlan { .. }
        | ClientMessage::DeclinePlan { .. }
        | ClientMessage::UndoPlan
        | ClientMessage::SetBlock { .. }
        | ClientMessage::MoveBlock { .. }
        | ClientMessage::ListLeftovers
        | ClientMessage::DeleteLeftover { .. }
        | ClientMessage::AnswerLeftover { .. }
        // To look at. None of them has a key in it.
        | ClientMessage::ListAudit { .. }
        | ClientMessage::GetSettings
        | ClientMessage::ListIntegrations
        | ClientMessage::RefreshIntegration { .. }
        | ClientMessage::Subscribe
        | ClientMessage::Status => true,

        // Settings and keys.
        ClientMessage::UpdateSettings(_)
        | ClientMessage::InitConfig
        | ClientMessage::ReloadCredentials { .. }
        // Accounts, and what's read from them or written there.
        | ClientMessage::ConnectIntegration { .. }
        | ClientMessage::PreviewDisconnect { .. }
        | ClientMessage::DisconnectIntegration { .. }
        | ClientMessage::ChooseCalendars { .. }
        | ClientMessage::ListMailAccounts
        | ClientMessage::ChooseMailAccount { .. }
        | ClientMessage::SetPlanCalendar { .. }
        // Backups.
        | ClientMessage::GetBackups
        | ClientMessage::SetBackups(_)
        | ClientMessage::MakeBackup
        | ClientMessage::ApplyRestore
        // The cloud copy. What a device may know of it is in `status`.
        | ClientMessage::GetCloud
        | ClientMessage::TurnOnCloud
        | ClientMessage::TurnOffCloud { .. }
        | ClientMessage::CheckCloud
        | ClientMessage::FindCloud
        | ClientMessage::ReplaceCloud { .. }
        // Devices: one that was stolen must not let another in, or keep itself in.
        | ClientMessage::ListDevices
        | ClientMessage::PairDevice { .. }
        | ClientMessage::CancelPairing
        | ClientMessage::RevokeDevice { .. }
        | ClientMessage::SetRemote(_) => false,
    }
}

fn device_may_see(event: &Event) -> bool {
    match event {
        Event::TurnStarted { .. }
        | Event::TextDelta { .. }
        | Event::Text { .. }
        | Event::ToolStarted { .. }
        | Event::ToolFinished { .. }
        | Event::ConfirmRequested { .. }
        | Event::ApprovalResolved { .. }
        | Event::TurnFinished { .. }
        | Event::ConversationUpdated { .. }
        | Event::ConversationDeleted { .. }
        | Event::WorkUpdated { .. }
        | Event::WorkImported
        | Event::ScheduleUpdated
        | Event::PlanUpdated
        | Event::SettingsUpdated
        | Event::IntegrationUpdated { .. }
        | Event::StatusUpdated { .. }
        // Says nothing but that `status` may have another line.
        | Event::CloudUpdated
        | Event::Lagged { .. } => true,
        Event::BackupsUpdated | Event::DevicesUpdated => false,
    }
}
