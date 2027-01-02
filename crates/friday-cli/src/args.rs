//! The command line. clap builds the parser and `--help` from these types: a doc comment is
//! the help text.
//!
//! Every command here belongs to a capability the app has too, or to a listed exemption
//! (`friday-protocol/src/capabilities.rs`); `parity.rs` checks it.

use std::path::PathBuf;

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Parser, Subcommand, ValueEnum};
use friday_protocol::{AuditOutcome, BlockStatus, GoalStatus, TaskStatus};
use serde::de::DeserializeOwned;

#[derive(Parser)]
#[command(name = "friday", version, about = "Talk to Friday")]
pub struct Cli {
    /// Config file (default: see `friday config path`).
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,
    /// The daemon's socket.
    #[arg(long, global = true)]
    pub socket: Option<PathBuf>,
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Chat with Friday (the default). Starts a new conversation unless told otherwise.
    Chat(ChatArgs),
    /// Ask one question and exit.
    Ask {
        question: Vec<String>,
        /// Run the agent in this process instead of connecting to fridayd.
        #[arg(long)]
        local: bool,
    },
    /// Stop what Friday is doing in a conversation. Nothing of that turn is saved.
    Stop { conversation: String },
    /// Carry on with a question that Friday couldn't finish answering.
    Retry {
        /// A conversation id, or its first letters (default: the latest).
        conversation: Option<String>,
    },

    /// List saved conversations, newest first.
    History {
        /// Only conversations whose title or messages contain this text.
        search: Option<String>,
        /// How many to show.
        #[arg(long, short = 'n', default_value_t = 20)]
        limit: u32,
        /// Include archived conversations.
        #[arg(long)]
        all: bool,
    },
    /// Print a saved conversation.
    Show {
        /// An id, or the start of one, from `friday history`.
        conversation: String,
    },
    /// Give a conversation another title.
    Rename {
        conversation: String,
        #[arg(required = true)]
        title: Vec<String>,
    },
    /// Hide a conversation from the usual lists. Nothing is deleted.
    Archive { conversation: String },
    /// Bring an archived conversation back.
    Unarchive { conversation: String },

    /// Delete a conversation and everything said in it, for good. `archive` only hides it.
    Delete {
        conversation: String,
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
    },

    /// List what Friday is waiting for you to approve.
    Approvals,
    /// Let Friday do something she asked about.
    Approve {
        /// An id, or the start of one, from `friday approvals`.
        approval: String,
    },
    /// Don't let Friday do something she asked about.
    Decline { approval: String },

    /// Show your goals and tasks.
    Board {
        /// Include done and dropped ones.
        #[arg(long)]
        all: bool,
    },
    /// Add or edit a goal.
    #[command(subcommand)]
    Goal(GoalCommand),
    /// Add or edit a task.
    #[command(subcommand)]
    Task(TaskCommand),
    /// Show your events and weekly routines, or say whether an event takes up your time.
    #[command(args_conflicts_with_subcommands = true)]
    Schedule {
        #[command(subcommand)]
        command: Option<ScheduleCommand>,
        /// The first day, YYYY-MM-DD (default: today).
        #[arg(long)]
        from: Option<String>,
        /// How many days, up to 62.
        #[arg(long, default_value_t = 7)]
        days: u32,
        /// Include cancelled events.
        #[arg(long)]
        all: bool,
    },
    /// Show when your work is planned and what Friday proposes, or change it.
    Plan {
        #[command(subcommand)]
        command: Option<PlanCommand>,
    },
    /// Show what Friday did, newest first.
    Audit {
        #[arg(long, short = 'n', default_value_t = 20)]
        limit: u32,
        /// Only calls that ended like this.
        #[arg(long, value_parser = named::<AuditOutcome>(&["ok", "error", "declined", "unknown_tool"]))]
        outcome: Option<AuditOutcome>,
        /// Only calls made in this conversation.
        #[arg(long)]
        conversation: Option<String>,
        /// Only entries older than this one, for the next page.
        #[arg(long, value_name = "ENTRY")]
        before: Option<i64>,
    },

    /// Show or change which model Friday uses and how she behaves.
    #[command(subcommand)]
    Settings(SettingsCommand),
    /// Save or remove API keys in the OS keychain.
    #[command(subcommand)]
    Auth(AuthCommand),
    /// Show your accounts and the integrations in friday.toml, or connect, disconnect or refresh one.
    Integrations {
        #[command(subcommand)]
        command: Option<IntegrationCommand>,
    },
    /// Find or create the config file.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Make an encrypted backup now, or say how backups are made.
    Backup {
        #[command(subcommand)]
        command: Option<BackupCommand>,
    },
    /// Go back to a backup. Shows what's in it and asks before anything changes.
    Restore {
        /// A backup file, or the name of one from `friday backup list`.
        backup: String,
    },
    /// Show how the encrypted copy in the cloud is doing, or turn it on or off.
    Cloud {
        #[command(subcommand)]
        command: Option<CloudCommand>,
    },
    /// Show whether your phone can reach Friday, or turn that on or off.
    Remote {
        #[command(subcommand)]
        command: Option<RemoteCommand>,
    },
    /// Show the devices that may reach Friday, add one, or take one's access away.
    Devices {
        #[command(subcommand)]
        command: Option<DeviceCommand>,
    },
    /// Show whether fridayd is running and which model it uses.
    Status,
    /// Manage the background daemon.
    #[command(subcommand)]
    Daemon(DaemonCommand),
    /// Print everything Friday does, as it happens, until Ctrl-C.
    Watch,
}

#[derive(Args, Default)]
pub struct ChatArgs {
    /// Run the agent in this process instead of connecting to fridayd.
    #[arg(long)]
    pub local: bool,
    /// Continue the most recent conversation.
    #[arg(long, short, conflicts_with = "conversation")]
    pub resume: bool,
    /// Continue this conversation (an id, or the start of one, from `friday history`).
    #[arg(long, short)]
    pub conversation: Option<String>,
}

#[derive(Subcommand)]
pub enum GoalCommand {
    /// Add a goal: an outcome you're working toward.
    Add {
        title: String,
        #[command(flatten)]
        fields: GoalFields,
    },
    /// Change a goal. Only what you give changes.
    Edit {
        /// An id, or the start of one, from `friday board`.
        goal: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        fields: GoalFields,
    },
    /// Have Friday suggest milestones for a goal, and choose which to keep.
    Milestones {
        /// An id, or the start of one, from `friday board`.
        goal: String,
        /// Which to keep, without asking: `all`, or numbers such as `1,3`.
        #[arg(long)]
        keep: Option<String>,
    },
}

#[derive(Args)]
pub struct GoalFields {
    #[arg(long, value_parser = named::<GoalStatus>(&["active", "paused", "done", "dropped"]))]
    pub status: Option<GoalStatus>,
    #[arg(long, value_parser = priority())]
    pub priority: Option<u8>,
    /// YYYY-MM-DD. "" clears it.
    #[arg(long, value_name = "DATE")]
    pub target: Option<String>,
    /// The goal that this one is a milestone of. "" makes it a goal of its own.
    #[arg(long, value_name = "GOAL")]
    pub part_of: Option<String>,
    /// "" clears them.
    #[arg(long)]
    pub notes: Option<String>,
}

#[derive(Subcommand)]
pub enum TaskCommand {
    /// Add a task.
    Add {
        title: String,
        #[command(flatten)]
        fields: TaskFields,
    },
    /// Change a task. Only what you give changes.
    Edit {
        /// An id, or the start of one, from `friday board`.
        task: String,
        #[arg(long)]
        title: Option<String>,
        #[command(flatten)]
        fields: TaskFields,
    },
    /// Put a task where you want it among those with the same status.
    Place {
        /// An id, or the start of one, from `friday board`.
        task: String,
        /// Goes right before this one. Without it, last.
        #[arg(long, value_name = "TASK")]
        before: Option<String>,
    },
    /// Put the tasks with this status back in order of due date and priority.
    Sort {
        #[arg(value_parser = named::<TaskStatus>(&["todo", "in_progress", "paused", "done", "dropped"]))]
        status: TaskStatus,
    },
    /// Find pages to consult for a task. Shows what it would search the web for, and asks first.
    Material {
        /// An id, or the start of one, from `friday board`.
        task: String,
        /// Search for exactly this, for pages that explain it.
        #[arg(long, value_name = "WORDS")]
        theory: Option<String>,
        /// Search for exactly this, for exercises.
        #[arg(long, value_name = "WORDS")]
        practice: Option<String>,
        /// Take a page off the task instead.
        #[arg(long, value_name = "LINK", conflicts_with_all = ["theory", "practice"])]
        drop: Option<String>,
    },
}

#[derive(Args)]
pub struct TaskFields {
    #[arg(long, value_parser = named::<TaskStatus>(&["todo", "in_progress", "paused", "done", "dropped"]))]
    pub status: Option<TaskStatus>,
    #[arg(long, value_parser = priority())]
    pub priority: Option<u8>,
    /// YYYY-MM-DD or YYYY-MM-DDTHH:MM. "" clears it.
    #[arg(long, value_name = "DATE")]
    pub due: Option<String>,
    /// Expected effort in minutes. 0 clears it.
    #[arg(long)]
    pub minutes: Option<u32>,
    /// The goal it serves, by id. "" clears it.
    #[arg(long)]
    pub goal: Option<String>,
    /// "" clears them.
    #[arg(long)]
    pub notes: Option<String>,
}

#[derive(Subcommand)]
pub enum ScheduleCommand {
    /// Say whether an event takes up your time, so that Friday plans around it.
    Busy {
        /// An id, or the start of one, from `friday schedule`.
        event: String,
        /// `auto` lets Friday decide: a timed event does unless its calendar marks it as free, and
        /// an all-day one doesn't.
        #[arg(value_enum)]
        busy: Busy,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Busy {
    Yes,
    No,
    Auto,
}

#[derive(Subcommand)]
pub enum PlanCommand {
    /// Have a plan made for your tasks that have an estimate. It's a proposal: nothing is planned
    /// until you approve it.
    Make {
        /// Work at most this much a day, just this once.
        #[arg(long, value_name = "MINUTES")]
        daily: Option<u32>,
        /// Be done this long before each deadline, just this once.
        #[arg(long, value_name = "HOURS")]
        buffer: Option<u32>,
    },
    /// Have Friday suggest the tasks that lead to a goal or an exam, or how long an assignment
    /// takes, and propose when to do them. They become tasks when you approve the plan.
    Prepare {
        /// A goal, an event or a task: its id, or the start of one, from `friday board` or
        /// `friday schedule`.
        item: String,
    },
    /// Change a task that the proposed plan suggests.
    #[command(group = clap::ArgGroup::new("change").required(true).multiple(true))]
    Task {
        /// An id, or the start of one, from `friday plan`.
        task: String,
        #[arg(long, group = "change")]
        title: Option<String>,
        /// How long it takes.
        #[arg(long, group = "change")]
        minutes: Option<u32>,
        /// Approve the rest without this task.
        #[arg(long, group = "change", conflicts_with_all = ["title", "minutes"])]
        leave_out: bool,
    },
    /// Change a block in the proposed plan.
    #[command(group = clap::ArgGroup::new("change").required(true).multiple(true))]
    Edit {
        /// An id, or the start of one, from `friday plan`.
        block: String,
        /// Another time, YYYY-MM-DDTHH:MM.
        #[arg(long, value_name = "TIME", group = "change")]
        start: Option<String>,
        /// Another length.
        #[arg(long, group = "change")]
        minutes: Option<u32>,
        /// Approve the rest without this change.
        #[arg(long, group = "change", conflicts_with_all = ["start", "minutes"])]
        leave_out: bool,
    },
    /// Approve the proposed plan, exactly as you saw it.
    Approve {
        /// The plan and its version, such as ab12cd34-1, from `friday plan`.
        #[arg(value_parser = plan_version)]
        plan: PlanVersion,
    },
    /// Say no to the proposed plan.
    Decline {
        #[arg(value_parser = plan_version)]
        plan: PlanVersion,
    },
    /// Take back the last plan you approved. What you changed since stays.
    Undo,
    /// Have the blocks you approve written to a calendar called Friday that you make in Google
    /// Calendar, or stop that. Off unless you turn it on.
    #[command(subcommand)]
    Calendar(PlanCalendarCommand),
    /// Say what became of a block.
    Block {
        block: String,
        /// `skipped` finds another time for its work, `dropped` means that it isn't needed, and
        /// `planned` takes back what you said.
        #[arg(value_parser = named::<BlockStatus>(&["done", "skipped", "dropped", "planned"]))]
        status: BlockStatus,
    },
    /// Give a block another time. Friday leaves it there.
    #[command(group = clap::ArgGroup::new("time").required(true).multiple(true))]
    Move {
        block: String,
        /// YYYY-MM-DDTHH:MM.
        #[arg(long, value_name = "TIME", group = "time")]
        start: Option<String>,
        #[arg(long, group = "time")]
        minutes: Option<u32>,
    },
}

#[derive(Subcommand)]
pub enum PlanCalendarCommand {
    /// Sign in to Google for this, and turn it on.
    On {
        /// Don't sign in again, only try again.
        #[arg(long)]
        saved: bool,
    },
    /// Stop writing there. What's in the calendar stays, for you to keep or delete.
    Off,
    /// Delete the events of blocks that aren't planned any more, which Friday couldn't delete by
    /// herself. If Google asks you to confirm, it shows what Google says, and you answer.
    CleanUp,
}

/// One version of a proposed plan, so that only what was seen can be approved.
#[derive(Clone)]
pub struct PlanVersion {
    pub plan: String,
    pub version: u32,
}

fn plan_version(text: &str) -> Result<PlanVersion, String> {
    let parts = text.rsplit_once('-');
    let version = parts.and_then(|(plan, version)| Some((plan, version.parse().ok()?)));
    let (plan, version) = version.ok_or("copy it from `friday plan`, such as ab12cd34-1")?;
    Ok(PlanVersion {
        plan: plan.to_string(),
        version,
    })
}

#[derive(Subcommand)]
pub enum SettingsCommand {
    /// Show the settings and where they are.
    Show,
    /// Change settings. They apply at once, and the file's comments stay.
    #[command(arg_required_else_help = true)]
    Set(Box<SettingsFields>),
}

#[derive(Args)]
pub struct SettingsFields {
    /// Use this provider, one of those in `friday settings show`.
    #[arg(long)]
    pub provider: Option<String>,
    /// Use this provider for conversations with private content, such as email. "" uses the
    /// usual one.
    #[arg(long)]
    pub private_provider: Option<String>,
    /// Use this provider while the usual one can't be reached. It has to be on this computer, such as
    /// ollama. "" waits for the internet.
    #[arg(long)]
    pub offline_provider: Option<String>,
    /// The model of that provider, or of the current one.
    #[arg(long)]
    pub model: Option<String>,
    /// The models that take over, in this order, when that provider's model has reached its daily
    /// limit, such as gemini-4-hydrogen,gemini-3.8-flash. "" stops at the limit instead.
    #[arg(long, value_name = "MODELS")]
    pub fallback_models: Option<String>,
    /// The assistant's name.
    #[arg(long)]
    pub name: Option<String>,
    /// What she calls you. "" clears it.
    #[arg(long)]
    pub user_name: Option<String>,
    /// Extra standing instructions. "" clears them.
    #[arg(long)]
    pub persona: Option<String>,
    #[command(flatten)]
    pub planner: PlannerFields,
}

#[derive(Args)]
pub struct PlannerFields {
    /// When you can work, such as 09:00-21:00. `off` for never.
    #[arg(long, value_name = "HOURS")]
    pub study_hours: Option<String>,
    /// Different hours on one day, such as sat=10:00-14:00 or sun=off. `sat=` makes it like the
    /// others. Repeat it for more days.
    #[arg(long, value_name = "DAY=HOURS", value_parser = day_and_hours)]
    pub study_on: Vec<(String, String)>,
    /// Minutes in the longest block of work.
    #[arg(long, value_name = "MINUTES")]
    pub longest_block: Option<u32>,
    /// Minutes in the shortest one.
    #[arg(long, value_name = "MINUTES")]
    pub shortest_block: Option<u32>,
    /// Minutes between blocks.
    #[arg(long = "break", value_name = "MINUTES")]
    pub pause: Option<u32>,
    /// Most minutes of work to plan in a day.
    #[arg(long, value_name = "MINUTES")]
    pub daily_limit: Option<u32>,
    /// Hours before its deadline that work should be done.
    #[arg(long, value_name = "HOURS")]
    pub buffer: Option<u32>,
    /// Whether Friday suggests by herself how to prepare for new exams, and how long new
    /// assignments take. That asks the model a few times a night at most.
    #[arg(long, value_name = "on|off", value_parser = on_or_off)]
    pub suggest: Option<bool>,
}

fn on_or_off(text: &str) -> Result<bool, String> {
    match text {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("write on or off".into()),
    }
}

fn day_and_hours(text: &str) -> Result<(String, String), String> {
    let (day, hours) = text
        .split_once('=')
        .ok_or("write a day and its hours, such as sat=10:00-14:00")?;
    Ok((day.to_string(), hours.to_string()))
}

#[derive(Subcommand)]
pub enum AuthCommand {
    /// Save a key for a provider in friday.toml, such as `claude`, or `tavily` for web search.
    Set { name: String },
    /// Remove a saved key.
    Remove { name: String },
}

#[derive(Subcommand)]
pub enum IntegrationCommand {
    /// Let Friday use an integration, until you disconnect it. For an account, such as `moodle`,
    /// this helps you sign in first.
    Connect {
        name: String,
        /// Use the sign-in that's already saved for this account.
        #[arg(long)]
        saved: bool,
    },
    /// Stop an integration. For an account, this also removes the saved sign-in, and for Google what
    /// was copied from it.
    Disconnect {
        name: String,
        /// Don't ask first.
        #[arg(long)]
        yes: bool,
    },
    /// See an account's calendars, and choose which ones Friday reads.
    Calendars {
        name: String,
        /// Read this one too. Can be given more than once.
        #[arg(long, value_name = "CALENDAR")]
        read: Vec<String>,
        /// Don't read this one, and delete what was copied from it. Can be given more than once.
        #[arg(long, value_name = "CALENDAR")]
        leave_out: Vec<String>,
    },
    /// See the accounts in this Mac's Mail app, and choose the one that Friday reads. She never reads the others.
    Mail {
        /// Read this one, by its name or its number in the list.
        #[arg(long, value_name = "ACCOUNT")]
        read: Option<String>,
        /// It's your Outlook mail, so "my Outlook email" means this. Without it, Friday guesses.
        #[arg(long, requires = "read", conflicts_with = "not_outlook")]
        outlook: bool,
        /// It isn't your Outlook mail.
        #[arg(long, requires = "read")]
        not_outlook: bool,
    },
    /// Start an integration again, and copy what's new in an account.
    Refresh { name: String },
}

#[derive(Subcommand)]
pub enum BackupCommand {
    /// Show your backups, and how the last one went.
    List,
    /// Back up every night, or when the computer next wakes.
    On {
        /// Where they go (default: iCloud Drive). "" goes back to that.
        #[arg(long, value_name = "PATH")]
        folder: Option<String>,
        /// How many to keep. Older ones are deleted.
        #[arg(long, value_name = "NUMBER")]
        keep: Option<u32>,
    },
    /// Stop backing up every night. The backups stay.
    Off,
    /// Choose the passphrase that backups are encrypted with.
    Passphrase,
}

#[derive(Subcommand)]
pub enum CloudCommand {
    /// Print the script that prepares a Supabase project, to paste in its SQL Editor.
    Script,
    /// Keep an encrypted copy of everything, as soon as something changes.
    On,
    /// Stop sending. The copy stays there.
    Off {
        /// Delete the copy there too.
        #[arg(long)]
        delete: bool,
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
    },
    /// Download the copy, and see whether it has exactly what's here.
    Check,
    /// Go on with the copy on this computer. The one that wrote it until now only reads after that.
    TakeOver {
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
    },
    /// What this computer hadn't sent when another one took over.
    Unsent,
    /// Write a new copy, with a new key, in the place of the one that's there.
    Replace {
        /// Delete the old one first, if there's no room for both.
        #[arg(long)]
        delete_first: bool,
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum RemoteCommand {
    /// Let paired devices reach Friday, through Tailscale (docs/operations.md).
    On {
        /// What the devices open, such as https://mac.tail1234.ts.net. Remembered for the next time.
        #[arg(long, value_name = "ADDRESS")]
        address: Option<String>,
        /// Where Tailscale finds Friday on this computer (default: 7433).
        #[arg(long)]
        port: Option<u16>,
    },
    /// Close it. The devices stay paired.
    Off,
}

#[derive(Subcommand)]
pub enum DeviceCommand {
    /// Pair a device: shows a code to type there within ten minutes.
    Add {
        /// What to call it, such as iPhone.
        #[arg(required = true)]
        name: Vec<String>,
    },
    /// Take back the code from `add`.
    Cancel,
    /// Take a device's access away at once, such as when it's lost.
    Revoke {
        #[arg(required = true)]
        name: Vec<String>,
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// Print where Friday reads its config.
    Path,
    /// Write the example config there, unless a config already exists.
    Init,
}

#[derive(Subcommand)]
pub enum DaemonCommand {
    /// Start fridayd in the background, unless it's running.
    Start,
}

/// Parses one of `names` into the protocol's enum, which knows its own names.
fn named<T: DeserializeOwned + Clone + Send + Sync + 'static>(
    names: &'static [&'static str],
) -> impl TypedValueParser<Value = T> {
    PossibleValuesParser::new(names).try_map(|name| serde_json::from_value(serde_json::Value::String(name)))
}

fn priority() -> impl TypedValueParser<Value = u8> {
    PossibleValuesParser::new(["high", "normal", "low"]).map(|name| match name.as_str() {
        "high" => 1,
        "low" => 3,
        _ => 2,
    })
}
