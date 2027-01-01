//! What the use cases need from the outside world. A port is a trait: the use cases say what
//! they need, and `friday-infrastructure` decides how (an HTTP call, a file, the keychain).

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use friday_domain::approvals::Permission;
use friday_domain::assistant::{StopReason, Usage};
use friday_domain::conversations::{ConversationId, PrivateSources};
use friday_domain::events::DomainEvent;
use friday_domain::integrations::{Account, FoundCalendar, FoundMailAccount, IntegrationName};
use friday_domain::messages::{ContentBlock, Message};
use friday_domain::models::{StandIn, UsedUp};
use friday_domain::planning::{Leftover, Seen, Watch, Write};
use friday_domain::schedule::{EventImport, ImportedEvent};
use friday_domain::settings::IntegrationSettings;
use friday_domain::web::{Page, SearchQuery, SearchResult, WebAddress};
use friday_domain::work::{ImportWindow, TaskImport};
use friday_domain::{ClientSource, Timestamp};
use serde_json::Value;

pub use crate::mail::Mailbox;

/// A tool as the model sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the tool's input object.
    pub input_schema: Value,
}

#[derive(Clone, Copy)]
pub struct ChatRequest<'a> {
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub max_tokens: u32,
    /// Told before a model on this computer is asked in the place of this one (`stand_in.rs`).
    pub on_stand_in: Option<&'a (dyn Fn(StandIn) + Send + Sync)>,
}

#[derive(Debug, Clone)]
pub struct ChatResponse {
    pub content: Vec<ContentBlock>,
    pub stop_reason: StopReason,
    pub usage: Usage,
}

/// Where a provider found its key. Never the key itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Keychain,
    Environment,
    /// None found. Fine for local servers.
    None,
}

/// A language model backend.
#[async_trait]
pub trait Provider: Send + Sync {
    /// The provider's name in `friday.toml`.
    fn name(&self) -> &str;
    /// The one that answers now.
    fn model(&self) -> String;
    /// Those that would answer first, if their daily allowance weren't used up.
    fn used_up(&self) -> Vec<UsedUp> {
        Vec::new()
    }
    fn key_source(&self) -> KeySource {
        KeySource::None
    }
    /// The model that couldn't be reached the last time, while another one on this computer answers.
    fn unreachable(&self) -> Option<String> {
        None
    }
    /// Sends a request and waits for the whole reply.
    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse>;

    /// Like [`chat`](Self::chat), but hands over text as the model writes it. The returned
    /// reply is still complete. A provider that can't stream leaves this as it is: `on_text`
    /// is never called and the reply arrives whole.
    async fn chat_streaming(&self, request: ChatRequest<'_>, _on_text: OnText<'_>) -> Result<ChatResponse> {
        self.chat(request).await
    }
}

/// The models Friday uses.
#[derive(Clone)]
pub struct Models {
    pub usual: Arc<dyn Provider>,
    /// For conversations with private content, when the user chose another one for those.
    pub private: Option<Arc<dyn Provider>>,
}

impl Models {
    /// The one that may see a conversation with content from these services.
    pub fn for_content(&self, private: &PrivateSources) -> &dyn Provider {
        match &self.private {
            Some(provider) if !private.is_empty() => provider.as_ref(),
            _ => self.usual.as_ref(),
        }
    }
}

/// Called with each piece of text as it arrives.
pub type OnText<'a> = &'a (dyn Fn(&str) + Send + Sync);

/// Something Friday can do. Each tool describes itself to the model with a JSON Schema and
/// runs when the model calls it.
#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;

    /// Whether it may run with this input, or Friday must ask the user first. Ask for
    /// anything that sends, deletes, books, pays or writes outside Friday's own records, and
    /// for anything that could carry private content to someone who doesn't have it.
    fn permission(&self, _input: &Value, _context: &ToolContext) -> Permission {
        Permission::Allowed
    }

    /// Runs the tool. What it returns goes back to the model.
    async fn call(&self, input: Value, context: &ToolContext) -> Result<ToolOutput>;
}

/// Where a tool is being called.
#[derive(Debug, Clone)]
pub struct ToolContext {
    pub conversation: ConversationId,
    /// Whose private content the conversation has in it, so far.
    pub private: PrivateSources,
    /// What the user said in it, in their own words.
    pub user_wrote: Vec<String>,
    /// The client that the turn was started on.
    pub source: Option<ClientSource>,
}

impl ToolContext {
    pub fn new(conversation: ConversationId) -> Self {
        Self {
            conversation,
            private: PrivateSources::default(),
            user_wrote: Vec::new(),
            source: None,
        }
    }
}

/// What a tool answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    /// For the model.
    pub text: String,
    /// It ran, but reports that it couldn't do what was asked.
    pub is_error: bool,
    /// What the audit log keeps instead of the start of `text`. For content that shouldn't
    /// be copied there, such as an email.
    pub summary: Option<String>,
    /// Whose private content is in `text`. Anyone's but the user's own words and the public
    /// web's: email, grades, calendars, what an integration says.
    pub private: PrivateSources,
}

impl From<String> for ToolOutput {
    fn from(text: String) -> Self {
        Self {
            text,
            is_error: false,
            summary: None,
            private: PrivateSources::default(),
        }
    }
}

impl From<&str> for ToolOutput {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

/// The tools the agent offers the model. Kept sorted by name, so the tool list
/// is the same on every request (that keeps prompt caching effective).
#[derive(Clone, Default)]
pub struct ToolRegistry {
    tools: BTreeMap<String, Arc<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, tool: impl Tool + 'static) {
        let tool: Arc<dyn Tool> = Arc::new(tool);
        self.tools.insert(tool.spec().name, tool);
    }

    /// Adds a tool unless its name is taken, so one from outside can't replace Friday's own.
    pub fn add(&mut self, tool: Arc<dyn Tool>) {
        self.tools.entry(tool.spec().name).or_insert(tool);
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.values().map(|tool| tool.spec()).collect()
    }
}

/// What an integration is.
#[derive(Debug, Clone, PartialEq)]
pub enum IntegrationKind {
    /// Someone's MCP server, from the settings.
    Program(IntegrationSettings),
    /// An account of the user's, read by one of Friday's own servers.
    Account(Account),
    /// [`Account::Mail`], with the id of the account in the Mail app that the user chose.
    MailApp(String),
}

/// An integration that's running.
pub struct Opened {
    pub tools: Vec<Arc<dyn Tool>>,
    /// For accounts, what to copy into Friday's records.
    pub items: Option<Arc<dyn AccountItems>>,
    /// For accounts that have mail.
    pub mailbox: Option<Arc<dyn Mailbox>>,
}

/// Runs integrations, each in a process of its own.
#[async_trait]
pub trait IntegrationHost: Send + Sync {
    /// Starts one, or starts it again if it's running, and returns what it offers. Always
    /// answers within a set time, whatever the server does. If it fails, the tools from the last
    /// time still work, or say what's wrong.
    async fn open(&self, name: &IntegrationName, kind: &IntegrationKind) -> Result<Opened>;
    /// Stops one, if it's running.
    async fn close(&self, name: &IntegrationName);
    /// Forgets how to sign in to an account.
    async fn sign_out(&self, account: Account) -> Result<()>;
    /// Whether this computer can have the account at all. Only a Mac has the Mail app.
    async fn offers(&self, account: Account) -> bool;
    /// The accounts in the Mail app. Opens it if it's closed, and waits while macOS asks the user
    /// whether Friday may use it.
    async fn mail_accounts(&self) -> Result<Vec<FoundMailAccount>>;
}

/// What an account has now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FoundItems {
    pub tasks: TaskImport,
    pub events: EventImport,
    /// Every calendar it has, if the user can choose which ones are read.
    pub calendars: Option<Vec<FoundCalendar>>,
}

/// An event that's here and wasn't in what the account answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingEvent {
    pub external_id: String,
    /// `None` if nobody knows which one it's in.
    pub calendar: Option<String>,
}

/// What the account says about one of those.
#[derive(Debug, Clone, PartialEq)]
pub enum Whereabouts {
    /// Deleted, cancelled or declined.
    Gone,
    /// At another time, or anything else that kept it out of the answer.
    There(Box<ImportedEvent>),
    /// The account has it, and doesn't let programs like Friday read it.
    HeldBack,
    /// It couldn't say this time.
    Unknown,
}

/// Reads an account's items.
#[async_trait]
pub trait AccountItems: Send + Sync {
    /// Everything it has. `window` says which days matter: there may be more tasks, but calendars
    /// are only read within it. `calendars` are the ids of those to read: `None` means all of them,
    /// and accounts without a choice of calendars ignore it.
    async fn fetch(&self, window: ImportWindow, calendars: Option<&[String]>) -> Result<FoundItems>;

    /// Asks about events that a complete answer didn't have. One answer for each, in the same order.
    /// Most accounts don't leave anything out, so what's missing there is gone.
    async fn look_for(&self, missing: &[MissingEvent], _calendars: &[String]) -> Result<Vec<Whereabouts>> {
        Ok(vec![Whereabouts::Gone; missing.len()])
    }
}

/// The calendar that the plan is copied to, if the user turned that on. This is the only thing in
/// Friday that writes to one of the user's accounts.
#[async_trait]
pub trait PlanCalendar: Send + Sync {
    /// Finds the calendar that the user made for this, and returns its id. Fails if it isn't
    /// theirs, or if there isn't exactly one.
    async fn find(&self) -> Result<String>;
    /// What's in that calendar. Fails rather than leaving something out.
    async fn look(&self, calendar: &str, watch: &Watch) -> Result<Seen>;
    /// Makes one change there, and returns the id of the event. An error doesn't mean that
    /// nothing was written: the answer may have been lost.
    async fn write(&self, calendar: &str, write: &Write, title: &str) -> Result<String>;
    /// Deletes the event of a block that isn't planned any more, after making sure that it's still
    /// as Friday left it. `reply` is what the user said when Google asked about this same one.
    async fn delete(&self, calendar: &str, leftover: &Leftover, reply: Option<&Reply>) -> Result<Deletion>;
    /// Forgets how to sign in to it.
    async fn sign_out(&self) -> Result<()>;
}

/// How deleting an event went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deletion {
    Deleted,
    /// It wasn't there any more.
    Gone,
    /// Nothing happened yet: Google wants to know from the user.
    Asks(Question),
    Declined,
    /// Google doesn't let programs like Friday do it.
    Refused,
    /// The user made it their own, so it was left alone.
    Changed,
}

/// Something that a service wants to know from the user before it does what Friday asked. It goes to
/// them word for word. Only a client can bring the answer: no tool and no model gets near it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Who asks, such as "Google Calendar".
    pub product: String,
    /// What Friday wants to use there.
    pub tool: String,
    /// What it's about, in Markdown.
    pub message: String,
    pub title: String,
    pub options: Vec<Choice>,
    /// What the service needs back to know which question this was.
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// What the user said to a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub state: String,
    /// `None` if they closed it without choosing.
    pub choice: Option<String>,
}

/// A service that searches the web.
#[async_trait]
pub trait WebSearch: Send + Sync {
    /// What the user knows it as, such as "Tavily".
    fn name(&self) -> &str;
    async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>>;
}

/// Fetches a page as text. It must never reach this computer or a private network, whatever
/// the address, its name or a redirect says.
#[async_trait]
pub trait PageReader: Send + Sync {
    async fn read(&self, address: &WebAddress) -> Result<Page>;
}

/// Keys and tokens, by account name, such as `gemini`.
pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>>;
    fn set(&self, account: &str, secret: &str) -> Result<()>;
    /// Returns whether there was one.
    fn delete(&self, account: &str) -> Result<bool>;

    /// Another program changed this one, or any of them if it doesn't say. A store that keeps what it has read
    /// reads it again.
    fn changed(&self, account: Option<&str>) {
        let _ = account;
    }

    /// Like [`get`](Self::get), but a store that can't be reached (common on headless Linux)
    /// counts as "no secret" instead of an error.
    fn get_or_none(&self, account: &str) -> Option<String> {
        self.get(account).unwrap_or_else(|err| {
            tracing::warn!("{err:#}");
            None
        })
    }
}

/// Tells the rest of Friday what changed.
pub trait EventPublisher: Send + Sync {
    fn publish(&self, event: DomainEvent);
}

/// The current time, as a port so tests can choose it.
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::new(chrono::Utc::now())
    }
}
