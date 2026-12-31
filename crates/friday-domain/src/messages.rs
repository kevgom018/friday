//! What is said in a conversation, in a shape no single model provider owns. Serializes to
//! the Claude Messages API shape, which is also how messages are stored.

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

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

    pub fn has_tool_results(&self) -> bool {
        let is_result = |block: &ContentBlock| matches!(block, ContentBlock::ToolResult { .. });
        self.content.iter().any(is_result)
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
