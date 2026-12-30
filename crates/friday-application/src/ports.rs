//! What the use cases need from the outside world. A port is a trait: the use cases say what
//! they need, and `friday-infrastructure` decides how (an HTTP call, a file, the keychain).

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use friday_domain::Timestamp;
use friday_domain::assistant::{StopReason, Usage};
use friday_domain::events::DomainEvent;
use friday_domain::messages::{ContentBlock, Message};
use serde_json::Value;

/// A tool as the model sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the tool's input object.
    pub input_schema: Value,
}

pub struct ChatRequest<'a> {
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub max_tokens: u32,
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
    fn model(&self) -> &str;
    fn key_source(&self) -> KeySource {
        KeySource::None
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

/// Called with each piece of text as it arrives.
pub type OnText<'a> = &'a (dyn Fn(&str) + Send + Sync);

/// Something Friday can do. Each tool describes itself to the model with a JSON Schema and
/// runs when the model calls it.
#[async_trait]
pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;

    /// Whether Friday must ask the user before running it. Say yes for anything
    /// that sends, deletes, books, pays or writes outside Friday's own records.
    fn needs_confirmation(&self) -> bool {
        false
    }

    /// Runs the tool. The returned text goes back to the model.
    async fn call(&self, input: Value) -> Result<String>;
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

    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools.values().map(|tool| tool.spec()).collect()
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
