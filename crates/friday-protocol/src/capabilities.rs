//! Everything the user can do with Friday, in either client. This list is how the CLI and the
//! app are kept equal (docs/decisions/0017-cli-and-app-parity.md):
//!
//! - every message belongs to a capability, or this crate doesn't compile ([`of`]);
//! - every CLI command does too, and sends what's listed here (`friday-cli/tests/parity.rs`);
//! - the app offers each one (`apps/desktop/src/parity.test.tsx`);
//! - the table in docs/features.md is generated from here.
//!
//! To add one: add it here, then follow the compiler and the failing tests.

use crate::ClientMessage;

/// Declares the enum and its table together, so neither can miss an entry.
macro_rules! capabilities {
    ($($name:ident {
        title: $title:literal,
        messages: [$($message:literal),*],
        cli: [$($cli:literal),+],
        app: $app:literal $(,)?
    })+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Capability { $($name),+ }

        impl Capability {
            pub const ALL: &[Self] = &[$(Self::$name),+];

            pub fn id(self) -> &'static str {
                match self { $(Self::$name => stringify!($name)),+ }
            }

            /// What the user can do.
            pub fn title(self) -> &'static str {
                match self { $(Self::$name => $title),+ }
            }

            /// The messages that do it. None for what each client does on its own machine.
            pub fn messages(self) -> &'static [&'static str] {
                match self { $(Self::$name => &[$($message),*]),+ }
            }

            /// Example command lines, without `friday`.
            pub fn cli(self) -> &'static [&'static str] {
                match self { $(Self::$name => &[$($cli),+]),+ }
            }

            /// Where it is in the app.
            pub fn app(self) -> &'static str {
                match self { $(Self::$name => $app),+ }
            }
        }
    };
}

capabilities! {
    Chat {
        title: "Chat with Friday, with tools, and see replies as they come",
        messages: ["chat"],
        cli: ["chat"],
        app: "Chats → New chat (⌘N)",
    }
    AskOnce {
        title: "Ask one quick question",
        messages: ["chat"],
        cli: ["ask 'what is due'"],
        app: "⌘K, type the question",
    }
    RetryTurn {
        title: "Carry on with a question that Friday couldn't finish answering",
        messages: ["get_conversation", "list_conversations", "chat"],
        cli: ["retry", "retry ab12"],
        app: "Chats → a conversation → Carry on",
    }
    StopTurn {
        title: "Stop what Friday is doing",
        messages: ["cancel_turn"],
        cli: ["stop ab12"],
        app: "Chats → Stop",
    }
    ListConversations {
        title: "List and search conversations, archived ones too",
        messages: ["list_conversations"],
        cli: ["history", "history exam --all -n 5"],
        app: "Chats, search field, Show archived",
    }
    ReadConversation {
        title: "Read a conversation",
        messages: ["get_conversation"],
        cli: ["show ab12"],
        app: "Chats → a conversation",
    }
    ContinueConversation {
        title: "Continue the latest conversation, or any other",
        messages: ["get_conversation", "list_conversations", "chat"],
        cli: ["chat --conversation ab12", "chat --resume"],
        app: "Chats → a conversation (the latest is on top)",
    }
    RenameConversation {
        title: "Rename a conversation",
        messages: ["rename_conversation"],
        cli: ["rename ab12 'Exam prep'"],
        app: "Chats → right-click a conversation, or Rename",
    }
    ArchiveConversation {
        title: "Archive a conversation and bring it back",
        messages: ["archive_conversation"],
        cli: ["archive ab12", "unarchive ab12"],
        app: "Chats → right-click a conversation, or Archive",
    }
    DeleteConversation {
        title: "Delete a conversation for good",
        messages: ["delete_conversation"],
        cli: ["delete ab12 --yes"],
        app: "Chats → right-click a conversation → Delete",
    }
    ListApprovals {
        title: "See what is waiting for a yes or no",
        messages: ["list_approvals"],
        cli: ["approvals"],
        app: "Approvals",
    }
    AnswerApproval {
        title: "Approve or decline, whichever client the request came from",
        messages: ["answer_approval"],
        cli: ["approve ab12", "decline ab12"],
        app: "Approvals, and in the conversation",
    }
    ViewWork {
        title: "See goals and tasks, closed ones too",
        messages: ["list_work"],
        cli: ["board", "board --all"],
        app: "Work board, Show closed",
    }
    CreateGoal {
        title: "Create a goal",
        messages: ["save_goal"],
        cli: ["goal add 'Pass Calculus' --status active --priority high --target 2027-05-20 --notes 'Room 204' --part-of ab12"],
        app: "Work board → New goal",
    }
    EditGoal {
        title: "Edit, keep, pause, reprioritize, finish or drop a goal",
        messages: ["save_goal"],
        cli: ["goal edit ab12 --title 'Pass Calculus II' --status paused --priority low --target '' --notes '' --part-of ''"],
        app: "Work board → a goal",
    }
    CreateTask {
        title: "Create a task",
        messages: ["save_task"],
        cli: ["task add 'Read chapter 7' --status todo --priority high --due 2027-01-15 --minutes 90 --goal ab12 --notes ''"],
        app: "Work board → New task",
    }
    EditTask {
        title: "Edit, keep, pause, reprioritize, finish or drop a task",
        messages: ["save_task"],
        cli: ["task edit ab12 --title 'Read' --status done --priority normal --due '' --minutes 0 --goal '' --notes ''"],
        app: "Work board → a task, or drag it to another column or onto a goal",
    }
    ArrangeTasks {
        title: "Put tasks in an order of your own, or back in order of due date and priority",
        messages: ["place_task", "sort_tasks"],
        cli: ["task place ab12 --before cd34", "task place ab12", "task sort todo"],
        app: "Work board → drag a card up or down, or ⋯ → Move up; Sort by due date",
    }
    ViewSchedule {
        title: "See events and routines, cancelled ones too",
        messages: ["list_schedule"],
        cli: ["schedule", "schedule --from 2027-01-11 --days 14 --all"],
        app: "Schedule, previous and next week, Show cancelled",
    }
    SetEventBusy {
        title: "Say whether an event takes up your time",
        messages: ["set_event_busy"],
        cli: ["schedule busy ab12 yes", "schedule busy ab12 no", "schedule busy ab12 auto"],
        app: "Schedule → an event",
    }
    ViewPlan {
        title: "See when Friday plans your work, and what she proposes",
        messages: ["get_plan"],
        cli: ["plan"],
        app: "Work board → Plan, and Schedule",
    }
    MakePlan {
        title: "Have a plan made, with more time a day or a shorter buffer just this once",
        messages: ["make_plan"],
        cli: ["plan make", "plan make --daily 240 --buffer 6"],
        app: "Work board → Plan my work",
    }
    PrepareWork {
        title: "Have Friday suggest the tasks for a goal or an exam, or how long an assignment takes",
        messages: ["prepare"],
        cli: ["plan prepare ab12"],
        app: "Work board → a goal or a task without an estimate → Suggest; Schedule → an event → Prepare for this",
    }
    SuggestMilestones {
        title: "Have Friday suggest milestones for a goal, and keep some",
        messages: ["suggest_milestones", "save_goal"],
        cli: ["goal milestones ab12 --keep all"],
        app: "Work board → a goal → Suggest milestones",
    }
    FindMaterial {
        title: "Find pages to consult for a task, after seeing what will be searched for",
        messages: ["suggest_searches", "find_material"],
        cli: ["task material ab12", "task material ab12 --theory 'limits explained' --practice 'limits exercises'"],
        app: "Work board → a task → Find study material",
    }
    DropMaterial {
        title: "Take a page off a task",
        messages: ["drop_material"],
        cli: ["task material ab12 --drop https://example.com/limits"],
        app: "Work board → a task → the × beside a page",
    }
    EditSuggestion {
        title: "Change a task that Friday suggests, or leave it out",
        messages: ["get_plan", "edit_suggestion"],
        cli: ["plan task ab12 --title 'Review limits' --minutes 60", "plan task ab12 --leave-out"],
        app: "Work board → Plan → a suggested task",
    }
    EditPlan {
        title: "Change a proposed plan: another time or length for a block, or leave it out",
        messages: ["get_plan", "edit_plan"],
        cli: ["plan edit ab12 --start 2027-01-15T16:00 --minutes 60", "plan edit ab12 --leave-out"],
        app: "Work board → Plan → a change",
    }
    AnswerPlan {
        title: "Approve or decline a proposed plan",
        messages: ["approve_plan", "decline_plan"],
        cli: ["plan approve ab12-1", "plan decline ab12-1"],
        app: "Work board → Plan → Approve, Decline",
    }
    UndoPlan {
        title: "Take back the last plan you approved",
        messages: ["undo_plan"],
        cli: ["plan undo"],
        app: "Work board → Plan → Undo last plan",
    }
    CopyPlan {
        title: "Have what you approve written to a calendar of your own in Google Calendar, or stop that",
        messages: ["set_plan_calendar"],
        cli: ["plan calendar on --saved", "plan calendar off"],
        app: "Settings → Connections → Plan in Google Calendar",
    }
    ClearCalendar {
        title: "Delete the events in Google Calendar of blocks that aren't planned any more, and answer Google if it asks",
        messages: ["list_leftovers", "delete_leftover", "answer_leftover"],
        cli: ["plan calendar clean-up"],
        app: "Settings → Connections → Plan in Google Calendar → Old events",
    }
    SetBlock {
        title: "Say that a planned block is done, skipped or not needed, or take that back",
        messages: ["set_block"],
        cli: ["plan block ab12 done", "plan block ab12 skipped", "plan block ab12 dropped", "plan block ab12 planned"],
        app: "Schedule → a block",
    }
    MoveBlock {
        title: "Move a planned block",
        messages: ["move_block"],
        cli: ["plan move ab12 --start 2027-01-15T16:00 --minutes 60"],
        app: "Schedule → drag a block or its edge, or a block → Move",
    }
    ViewAudit {
        title: "See everything Friday did, filtered and page by page",
        messages: ["list_audit"],
        cli: ["audit", "audit --outcome declined --conversation ab12 --before 40 -n 10"],
        app: "Audit, filters, Show older",
    }
    ViewSettings {
        title: "See the settings and where they are",
        messages: ["get_settings"],
        cli: ["settings show", "config path"],
        app: "Settings",
    }
    EditSettings {
        title: "Change provider, provider for private content, the one for when the internet is down, model, names, persona, and how to plan",
        messages: ["update_settings"],
        cli: ["settings set --provider claude --private-provider ollama --offline-provider ollama --model claude-x --fallback-models claude-y,claude-z --name Friday --user-name boss --persona ''",
            "settings set --study-hours 09:00-21:00 --study-on sat=10:00-14:00 --study-on sun=off --longest-block 90 --shortest-block 30 --break 15 --daily-limit 180 --buffer 24 --suggest off"],
        app: "Settings",
    }
    InitConfig {
        title: "Create the annotated friday.toml",
        messages: ["init_config"],
        cli: ["config init"],
        app: "Settings → Create friday.toml (when there is none)",
    }
    SaveKey {
        title: "Save a key in the OS keychain, for a model provider or web search",
        messages: ["reload_credentials"],
        cli: ["auth set gemini", "auth set tavily"],
        app: "Settings → Keys → Save",
    }
    RemoveKey {
        title: "Remove a saved key",
        messages: ["reload_credentials"],
        cli: ["auth remove gemini"],
        app: "Settings → Keys → Remove",
    }
    ViewIntegrations {
        title: "See the integrations, how each is doing and when it last answered",
        messages: ["list_integrations"],
        cli: ["integrations"],
        app: "Settings → Connections",
    }
    SignIn {
        title: "Sign in to an account (Moodle, Google or Outlook) and connect it",
        messages: ["connect_integration"],
        cli: [
            "integrations connect moodle",
            "integrations connect google",
            "integrations connect outlook"
        ],
        app: "Settings → Connections → Connect, for an account",
    }
    ConnectIntegration {
        title: "Connect an integration, so Friday can use it",
        messages: ["connect_integration"],
        cli: ["integrations connect weather", "integrations connect moodle --saved"],
        app: "Settings → Connections → Connect",
    }
    DisconnectIntegration {
        title: "Disconnect an integration, and see what goes with it",
        messages: ["preview_disconnect", "disconnect_integration"],
        cli: ["integrations disconnect weather", "integrations disconnect google --yes"],
        app: "Settings → Connections → Disconnect",
    }
    ChooseCalendars {
        title: "Choose which of an account's calendars Friday reads",
        messages: ["list_integrations", "choose_calendars"],
        cli: ["integrations calendars google", "integrations calendars google --read Classes --leave-out Holidays"],
        app: "Settings → Connections → Google → Choose calendars",
    }
    ChooseMailAccount {
        title: "Let Friday read one account in this Mac's Mail app, and say whether it's your Outlook mail",
        messages: ["list_mail_accounts", "choose_mail_account"],
        cli: [
            "integrations connect mail",
            "integrations mail --read University --outlook",
            "integrations mail --read Home --not-outlook"
        ],
        app: "Settings → Connections → Mail on this Mac → Connect",
    }
    RefreshIntegration {
        title: "Refresh an integration now",
        messages: ["refresh_integration"],
        cli: ["integrations refresh weather"],
        app: "Settings → Connections → Refresh",
    }
    ViewBackups {
        title: "See your backups, and how the last one went",
        messages: ["get_backups"],
        cli: ["backup list"],
        app: "Settings → Backups",
    }
    MakeBackup {
        title: "Make an encrypted backup now",
        messages: ["make_backup"],
        cli: ["backup"],
        app: "Settings → Backups → Back up now",
    }
    SetBackups {
        title: "Back up every night or stop, and choose the folder and how many to keep",
        messages: ["set_backups"],
        cli: ["backup on --folder ~/Documents/Friday --keep 7", "backup off"],
        app: "Settings → Backups → Back up every night, Folder, Keep",
    }
    SetPassphrase {
        title: "Choose the passphrase that backups and the cloud copy are encrypted with",
        messages: ["reload_credentials"],
        cli: ["backup passphrase"],
        app: "Settings → Backups → Choose a passphrase",
    }
    RestoreBackup {
        title: "Go back to a backup, on this computer or another one",
        messages: ["apply_restore"],
        cli: ["restore friday-20270112T070000Z.tar.age"],
        app: "Settings → Backups → Restore",
    }
    ViewCloud {
        title: "See how the encrypted copy in the cloud is doing",
        messages: ["get_cloud"],
        cli: ["cloud"],
        app: "Settings → Cloud copy",
    }
    SetUpCloud {
        title: "Get the script that prepares your Supabase project, and save the connection",
        messages: ["reload_credentials"],
        cli: ["cloud script", "auth set supabase"],
        app: "Settings → Cloud copy → Set up",
    }
    TurnOnCloud {
        title: "Keep an encrypted copy of everything in Supabase",
        messages: ["turn_on_cloud"],
        cli: ["cloud on"],
        app: "Settings → Cloud copy → Keep a copy in the cloud",
    }
    TurnOffCloud {
        title: "Stop sending to the cloud copy, and delete it there if you want",
        messages: ["turn_off_cloud"],
        cli: ["cloud off", "cloud off --delete --yes"],
        app: "Settings → Cloud copy → Keep a copy in the cloud, Delete the copy",
    }
    CheckCloud {
        title: "Download the cloud copy, and see whether it has exactly what's here",
        messages: ["check_cloud"],
        cli: ["cloud check"],
        app: "Settings → Cloud copy → Check the copy",
    }
    ReplaceCloud {
        title: "Compare the cloud copy with what's here, and write a new one with a new key",
        messages: ["find_cloud", "replace_cloud"],
        cli: ["cloud replace --yes", "cloud replace --delete-first --yes"],
        app: "Settings → Cloud copy → Write a new copy",
    }
    TakeOverCloud {
        title: "Go on with the cloud copy on this computer, so that the other one only reads",
        messages: ["find_cloud", "take_over_cloud"],
        cli: ["cloud take-over --yes"],
        app: "Settings → Cloud copy → Take over",
    }
    ViewUnsent {
        title: "See what this computer hadn't sent when another one took over",
        messages: ["list_unsent"],
        cli: ["cloud unsent"],
        app: "Settings → Cloud copy → What wasn't sent",
    }
    ViewDevices {
        title: "See whether your phone can reach Friday, and which devices may",
        messages: ["list_devices"],
        cli: ["remote", "devices"],
        app: "Settings → Devices",
    }
    SetRemote {
        title: "Turn remote access on or off",
        messages: ["set_remote"],
        cli: ["remote on --address https://mac.example --port 7433", "remote off"],
        app: "Settings → Devices → Let my devices reach Friday",
    }
    PairDevice {
        title: "Pair a device with a code, or take the code back",
        messages: ["pair_device", "cancel_pairing"],
        cli: ["devices add iPhone", "devices cancel"],
        app: "Settings → Devices → Pair a device",
    }
    RevokeDevice {
        title: "Take a device's access away",
        messages: ["revoke_device"],
        cli: ["devices revoke iPhone --yes"],
        app: "Settings → Devices → Revoke",
    }
    Status {
        title: "See whether fridayd is running, and its model",
        messages: ["status"],
        cli: ["status"],
        app: "Bottom of the sidebar",
    }
    StartDaemon {
        title: "Start fridayd",
        messages: [],
        cli: ["daemon start"],
        app: "The screen shown when it isn't running",
    }
    Watch {
        title: "Watch everything Friday does, live",
        messages: ["subscribe"],
        cli: ["watch"],
        app: "Everywhere: chats, badges and lists update by themselves",
    }
}

/// The capabilities a message serves. A new message doesn't compile until it's added here.
pub fn of(message: &ClientMessage) -> &'static [Capability] {
    use Capability::*;
    match message {
        ClientMessage::Chat { .. } => &[Chat, AskOnce, RetryTurn, ContinueConversation],
        ClientMessage::CancelTurn { .. } => &[StopTurn],
        ClientMessage::ListConversations { .. } => &[ListConversations, RetryTurn, ContinueConversation],
        ClientMessage::GetConversation { .. } => &[ReadConversation, RetryTurn, ContinueConversation],
        ClientMessage::RenameConversation { .. } => &[RenameConversation],
        ClientMessage::ArchiveConversation { .. } => &[ArchiveConversation],
        ClientMessage::DeleteConversation { .. } => &[DeleteConversation],
        ClientMessage::ListApprovals => &[ListApprovals],
        ClientMessage::AnswerApproval { .. } => &[AnswerApproval],
        ClientMessage::ListWork { .. } => &[ViewWork],
        ClientMessage::SaveGoal(_) => &[CreateGoal, EditGoal, SuggestMilestones],
        ClientMessage::SaveTask(_) => &[CreateTask, EditTask],
        ClientMessage::PlaceTask { .. } | ClientMessage::SortTasks { .. } => &[ArrangeTasks],
        ClientMessage::SuggestMilestones { .. } => &[SuggestMilestones],
        ClientMessage::SuggestSearches { .. } | ClientMessage::FindMaterial { .. } => &[FindMaterial],
        ClientMessage::DropMaterial { .. } => &[DropMaterial],
        ClientMessage::ListSchedule { .. } => &[ViewSchedule],
        ClientMessage::SetEventBusy { .. } => &[SetEventBusy],
        ClientMessage::GetPlan { .. } => &[ViewPlan, EditPlan, EditSuggestion],
        ClientMessage::MakePlan(_) => &[MakePlan],
        ClientMessage::Prepare { .. } => &[PrepareWork],
        ClientMessage::EditSuggestion { .. } => &[EditSuggestion],
        ClientMessage::EditPlan { .. } => &[EditPlan],
        ClientMessage::ApprovePlan { .. } | ClientMessage::DeclinePlan { .. } => &[AnswerPlan],
        ClientMessage::UndoPlan => &[UndoPlan],
        ClientMessage::SetPlanCalendar { .. } => &[CopyPlan],
        ClientMessage::ListLeftovers | ClientMessage::DeleteLeftover { .. } | ClientMessage::AnswerLeftover { .. } => {
            &[ClearCalendar]
        }
        ClientMessage::SetBlock { .. } => &[SetBlock],
        ClientMessage::MoveBlock { .. } => &[MoveBlock],
        ClientMessage::ListAudit { .. } => &[ViewAudit],
        ClientMessage::GetSettings => &[ViewSettings],
        ClientMessage::UpdateSettings(_) => &[EditSettings],
        ClientMessage::InitConfig => &[InitConfig],
        ClientMessage::ReloadCredentials { .. } => &[SaveKey, RemoveKey, SetPassphrase, SetUpCloud],
        ClientMessage::GetBackups => &[ViewBackups],
        ClientMessage::MakeBackup => &[MakeBackup],
        ClientMessage::SetBackups(_) => &[SetBackups],
        ClientMessage::ApplyRestore => &[RestoreBackup],
        ClientMessage::GetCloud => &[ViewCloud],
        ClientMessage::TurnOnCloud => &[TurnOnCloud],
        ClientMessage::TurnOffCloud { .. } => &[TurnOffCloud],
        ClientMessage::CheckCloud => &[CheckCloud],
        ClientMessage::FindCloud => &[ReplaceCloud, TakeOverCloud],
        ClientMessage::ReplaceCloud { .. } => &[ReplaceCloud],
        ClientMessage::TakeOverCloud { .. } => &[TakeOverCloud],
        ClientMessage::ListUnsent => &[ViewUnsent],
        ClientMessage::ListDevices => &[ViewDevices],
        ClientMessage::PairDevice { .. } | ClientMessage::CancelPairing => &[PairDevice],
        ClientMessage::RevokeDevice { .. } => &[RevokeDevice],
        ClientMessage::SetRemote(_) => &[SetRemote],
        ClientMessage::ListIntegrations => &[ViewIntegrations, ChooseCalendars],
        ClientMessage::ChooseCalendars { .. } => &[ChooseCalendars],
        ClientMessage::ListMailAccounts | ClientMessage::ChooseMailAccount { .. } => &[ChooseMailAccount],
        ClientMessage::ConnectIntegration { .. } => &[SignIn, ConnectIntegration],
        ClientMessage::PreviewDisconnect { .. } | ClientMessage::DisconnectIntegration { .. } => {
            &[DisconnectIntegration]
        }
        ClientMessage::RefreshIntegration { .. } => &[RefreshIntegration],
        ClientMessage::Subscribe => &[Watch],
        ClientMessage::Status => &[Status],
    }
}

/// Something only one client has, on purpose.
pub struct Exemption {
    pub only_in: Client,
    pub what: &'static str,
    pub reason: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Client {
    Cli,
    App,
    /// The app on a paired phone, which has the app's screens and may do less (docs/decisions/0042).
    Phone,
}

/// Agreed with the owner on 2026-12-29, and what's about phones on 2026-12-31. Not a place for work that isn't done yet.
pub const EXEMPTIONS: &[Exemption] = &[
    Exemption {
        only_in: Client::Cli,
        what: "`--local`",
        reason: "Runs Friday inside the command, for development. The app starts fridayd instead.",
    },
    Exemption {
        only_in: Client::Cli,
        what: "`--config`, `--socket`",
        reason: "Point one command at another instance. The app takes FRIDAY_CONFIG and FRIDAY_DATA_DIR.",
    },
    Exemption {
        only_in: Client::Cli,
        what: "`/new`, `/quit`, ids by their first letters",
        reason: "Ways of typing what the app does by clicking.",
    },
    Exemption {
        only_in: Client::App,
        what: "⌘K palette, shortcuts, window controls",
        reason: "Ways of clicking what the CLI does by typing.",
    },
    Exemption {
        only_in: Client::App,
        what: "Light, dark or system appearance",
        reason: "A terminal has its own colors.",
    },
    Exemption {
        only_in: Client::App,
        what: "Hiding the sidebar (⌘B)",
        reason: "A terminal has no sidebar.",
    },
    Exemption {
        only_in: Client::App,
        what: "Asking before a link in an answer opens, if neither you nor a search gave it",
        reason: "A terminal shows the whole address of every link, and the app only its words.",
    },
    Exemption {
        only_in: Client::Phone,
        what: "Typing the code that pairs it",
        reason: "It's how a phone gets to Friday. The clients on the computer are there already.",
    },
    Exemption {
        only_in: Client::Phone,
        what: "Turning its notifications on or off",
        reason: "Only the phone can ask its owner and its maker. The computer shows which devices have them.",
    },
];

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// One of each message, built from what the capabilities say exists.
    fn example(kind: &str) -> ClientMessage {
        let mut wire = json!({
            "text": "x", "conversation": "x", "title": "x", "approval": "x", "approve": true, "name": "x", "event": "x",
            "plan": "x", "version": 1, "block": "x", "task": "x", "item": "x", "status": "done", "on": true, "goal": "x", "link": "x", "question": "x",
            "calendars": [], "device": "x", "account": "x", "is_outlook": true, "seen": "0:",
            "type": kind,
        });
        if ["update_settings", "save_goal", "save_task", "set_backups", "set_remote"].contains(&kind) {
            wire = json!({"type": kind}); // every field may be missing, and some mean something else here
        }
        serde_json::from_value(wire).unwrap_or_else(|err| panic!("`{kind}` isn't a message: {err}"))
    }

    #[test]
    fn the_table_and_the_messages_agree() {
        for capability in Capability::ALL {
            for kind in capability.messages() {
                let message = example(kind);
                assert!(of(&message).contains(capability), "{kind} should list {capability:?}");
                for other in of(&message) {
                    assert!(other.messages().contains(kind), "{other:?} should list {kind}");
                }
                assert_eq!(serde_json::to_value(&message).unwrap()["type"], Value::from(*kind));
            }
        }
    }
}
