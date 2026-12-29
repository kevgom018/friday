//! A provider-neutral view of a chat with tools, and the adapters that speak to real models.
//!
//! Conversations are stored in this crate's own types. Each [`Provider`] converts them
//! to its wire format, so you can switch models without touching the agent loop.

pub mod claude;
pub mod openai_compat;

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::config::ProviderConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

/// One piece of a message. Serializes to the Claude Messages API shape.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        is_error: bool,
    },
    /// A provider-specific block (such as a Claude `thinking` block) kept verbatim,
    /// because some providers require it to be sent back unchanged.
    Opaque(Value),
}

/// The block types this crate understands, in wire format.
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum KnownBlock {
    Text {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
}

impl Serialize for ContentBlock {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let known = match self.clone() {
            ContentBlock::Opaque(value) => return value.serialize(serializer),
            ContentBlock::Text { text } => KnownBlock::Text { text },
            ContentBlock::ToolUse { id, name, input } => KnownBlock::ToolUse { id, name, input },
            ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => KnownBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            },
        };
        known.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ContentBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = value.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("text" | "tool_use" | "tool_result")) {
            return Ok(ContentBlock::Opaque(value));
        }
        Ok(match serde_json::from_value(value).map_err(D::Error::custom)? {
            KnownBlock::Text { text } => ContentBlock::Text { text },
            KnownBlock::ToolUse { id, name, input } => ContentBlock::ToolUse { id, name, input },
            KnownBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => ContentBlock::ToolResult {
                tool_use_id,
                content,
                is_error,
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<ContentBlock>,
}

impl Message {
    pub fn user(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::User,
            content,
        }
    }

    pub fn assistant(content: Vec<ContentBlock>) -> Self {
        Self {
            role: Role::Assistant,
            content,
        }
    }

    /// All text blocks, joined with newlines.
    pub fn text(&self) -> String {
        text_of(&self.content)
    }

    /// A user message that carries only typed text (not tool results).
    pub fn is_plain_user(&self) -> bool {
        self.role == Role::User
            && self
                .content
                .iter()
                .all(|block| matches!(block, ContentBlock::Text { .. }))
    }
}

/// The tag that opens the runtime context block Friday puts at the start of each user
/// message (local time and the like). Transcripts and titles skip it.
pub const RUNTIME_CONTEXT_TAG: &str = "<context>";

pub fn is_runtime_context(text: &str) -> bool {
    text.starts_with(RUNTIME_CONTEXT_TAG)
}

pub fn text_of(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A tool as the model sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    ToolUse,
    MaxTokens,
    Refusal,
    /// The model paused a long turn; send the reply back to let it continue.
    PauseTurn,
    Other(String),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Debug, Clone)]
pub struct ChatResponse {
    pub content: Vec<ContentBlock>,
    pub stop_reason: StopReason,
    pub usage: Usage,
}

#[async_trait]
pub trait Provider: Send + Sync {
    /// The provider's name in `friday.toml`.
    fn name(&self) -> &str;
    fn model(&self) -> &str;
    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse>;
}

pub fn build_provider(name: &str, config: &ProviderConfig) -> Result<Arc<dyn Provider>> {
    Ok(match config {
        ProviderConfig::Anthropic {
            model,
            effort,
            fallbacks,
        } => Arc::new(claude::ClaudeProvider::new(name, model, effort.clone(), *fallbacks)?),
        ProviderConfig::OpenaiCompatible {
            base_url,
            model,
            api_key_env,
            reasoning_effort,
        } => Arc::new(openai_compat::OpenAiCompatProvider::new(
            name,
            base_url,
            model,
            api_key_env.as_deref(),
            reasoning_effort.clone(),
        )?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn known_blocks_round_trip_in_claude_shape() {
        let block = ContentBlock::ToolUse {
            id: "toolu_1".into(),
            name: "get_current_time".into(),
            input: json!({}),
        };
        let wire = serde_json::to_value(&block).unwrap();
        assert_eq!(
            wire,
            json!({"type": "tool_use", "id": "toolu_1", "name": "get_current_time", "input": {}})
        );
        assert_eq!(serde_json::from_value::<ContentBlock>(wire).unwrap(), block);
    }

    #[test]
    fn unknown_blocks_are_kept_verbatim() {
        let wire = json!({"type": "thinking", "thinking": "", "signature": "abc"});
        let block: ContentBlock = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(block, ContentBlock::Opaque(wire.clone()));
        assert_eq!(serde_json::to_value(&block).unwrap(), wire);
    }
}
