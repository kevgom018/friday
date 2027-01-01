//! Claude through the official Anthropic Rust SDK (`anthropic` crate).
//!
//! Requests go to the beta Messages endpoint so Friday can turn on server-side refusal
//! fallbacks. Messages and tools are converted through serde: Friday's message types
//! already serialize in the Messages API's wire shape.

use ::anthropic::Client;
use ::anthropic::types::beta::messages::{
    BetaFallbacksParam, BetaMessageParam, BetaOutputConfig, BetaTool, MessageCreateParams,
};
use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use friday_application::ports::{ChatRequest, ChatResponse, KeySource, OnText, Provider, SecretStore};
use friday_domain::assistant::{StopReason, TurnedDown, Usage};
use friday_domain::messages::{ContentBlock, Message};
use friday_domain::models::NotReached;

use super::ToolWire;
use super::openai_compat::TOOL_CALL_EXTRA;

const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub struct ClaudeProvider {
    name: String,
    model: String,
    effort: Option<String>,
    fallbacks: bool,
    key_source: KeySource,
    client: Client,
}

impl ClaudeProvider {
    /// Credentials, first match wins: a key saved with `friday auth set <name>`, then
    /// whatever the SDK finds itself (`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`,
    /// or an `ant auth login` sign-in).
    pub fn new(
        name: &str,
        model: &str,
        effort: Option<String>,
        fallbacks: bool,
        secrets: &dyn SecretStore,
    ) -> Result<Self> {
        let (client, key_source) = match secrets.get_or_none(name) {
            Some(key) => (
                Client::new(key).context("could not set up the Claude client")?,
                KeySource::Keychain,
            ),
            None => (
                Client::from_env().context(
                    "no Claude credentials found: run `ant auth login`, set ANTHROPIC_API_KEY, \
                     or save a key with `friday auth set claude`",
                )?,
                KeySource::Environment,
            ),
        };
        Ok(Self {
            name: name.into(),
            model: model.into(),
            effort,
            fallbacks,
            key_source,
            client,
        })
    }

    fn params(&self, request: ChatRequest<'_>) -> Result<MessageCreateParams> {
        let messages = request
            .messages
            .iter()
            .map(|message| sdk::<BetaMessageParam>(serde_json::to_value(without_foreign_blocks(message))?))
            .collect::<Result<Vec<_>>>()?;

        let mut params = MessageCreateParams::new(self.model.clone(), messages, i64::from(request.max_tokens))
            .system(request.system.to_string());
        for tool in request.tools {
            let tool = ToolWire {
                name: &tool.name,
                description: &tool.description,
                input_schema: &tool.input_schema,
            };
            params = params.add_tool(sdk::<BetaTool>(serde_json::to_value(tool)?)?);
        }
        if let Some(effort) = &self.effort {
            params = params.output_config(sdk::<BetaOutputConfig>(json!({ "effort": effort }))?);
        }
        if self.fallbacks {
            params = params.add_beta(FALLBACK_BETA).fallbacks(BetaFallbacksParam::Default);
        }
        Ok(params)
    }
}

/// Drops blocks another provider left in a conversation that switched to Claude, such as
/// Gemini's thought signatures. Claude's own opaque blocks (thinking) stay.
fn without_foreign_blocks(message: &Message) -> Message {
    let content = message
        .content
        .iter()
        .filter(|block| !matches!(block, ContentBlock::Opaque(value) if value["type"] == TOOL_CALL_EXTRA))
        .cloned()
        .collect();
    Message {
        role: message.role,
        content,
    }
}

/// Builds an SDK type from its JSON wire shape.
fn sdk<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).context("could not convert a request for the Anthropic SDK")
}

#[async_trait]
impl Provider for ClaudeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> String {
        self.model.clone()
    }

    fn key_source(&self) -> KeySource {
        self.key_source
    }

    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        self.chat_streaming(request, &|_| {}).await
    }

    async fn chat_streaming(&self, request: ChatRequest<'_>, on_text: OnText<'_>) -> Result<ChatResponse> {
        let params = self.params(request)?;
        let mut stream = self
            .client
            .beta()
            .messages()
            .create_stream(&params)
            .accumulate()
            .await
            .map_err(failed)?;
        while let Some(event) = stream.try_next().await.map_err(failed)? {
            if let Some(text) = event.text_delta() {
                on_text(text);
            }
        }
        let reply = stream.final_message().await.map_err(failed)?;

        let content: Vec<ContentBlock> =
            serde_json::from_value(serde_json::to_value(&reply.content)?).context("could not read Claude's reply")?;
        let stop_reason = match serde_json::to_value(&reply.stop_reason)? {
            Value::String(reason) => parse_stop_reason(&reason),
            other => StopReason::Other(other.to_string()),
        };

        Ok(ChatResponse {
            content: drop_declined_turn(content),
            stop_reason,
            usage: Usage {
                input_tokens: reply.usage.input_tokens as u64,
                output_tokens: reply.usage.output_tokens as u64,
            },
        })
    }
}

fn failed(err: impl Into<::anthropic::Error>) -> anyhow::Error {
    let err = err.into();
    let status = err.status().map(|status| status.as_u16());
    // The SDK has tried again a few times by then.
    let is_lost = match &err {
        ::anthropic::Error::Connection(_) => true,
        ::anthropic::Error::Timeout(timeout) => timeout.is_connect(),
        _ => false,
    };
    let err = anyhow::Error::from(err).context("the Claude API request failed");
    if is_lost {
        return NotReached(format!("{err:#}")).into();
    }
    match status {
        // About the request itself. The others, such as "overloaded", are worth another try.
        Some(400 | 413 | 422) => TurnedDown(format!("{err:#}")).into(),
        _ => err,
    }
}

fn parse_stop_reason(reason: &str) -> StopReason {
    match reason {
        "end_turn" | "stop_sequence" => StopReason::EndTurn,
        "tool_use" => StopReason::ToolUse,
        "max_tokens" => StopReason::MaxTokens,
        "refusal" => StopReason::Refusal,
        "pause_turn" => StopReason::PauseTurn,
        other => StopReason::Other(other.into()),
    }
}

/// When a fallback model took over, everything before the last `fallback` block came
/// from the model that declined. Drop it and keep the `fallback` block onwards.
fn drop_declined_turn(content: Vec<ContentBlock>) -> Vec<ContentBlock> {
    let last_fallback = content.iter().rposition(|block| {
        matches!(block, ContentBlock::Opaque(value) if value.get("type").and_then(Value::as_str) == Some("fallback"))
    });
    match last_fallback {
        Some(index) => content.into_iter().skip(index).collect(),
        None => content,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declined_turn_is_dropped() {
        let content = vec![
            ContentBlock::Text {
                text: "from the model that declined".into(),
            },
            ContentBlock::Opaque(json!({"type": "fallback"})),
            ContentBlock::Text {
                text: "from the fallback model".into(),
            },
        ];
        let kept = drop_declined_turn(content);
        assert_eq!(kept.len(), 2);
        assert_eq!(friday_domain::messages::text_of(&kept), "from the fallback model");
    }

    #[test]
    fn foreign_blocks_are_dropped() {
        let message = Message::assistant(vec![
            ContentBlock::Opaque(json!({"type": TOOL_CALL_EXTRA, "tool_call_id": "a"})),
            ContentBlock::Opaque(json!({"type": "thinking", "thinking": ""})),
            ContentBlock::Text { text: "hi".into() },
        ]);
        let kept = without_foreign_blocks(&message);
        assert_eq!(kept.content, message.content[1..]);
    }

    #[test]
    fn stop_reasons_map() {
        assert_eq!(parse_stop_reason("tool_use"), StopReason::ToolUse);
        assert_eq!(parse_stop_reason("refusal"), StopReason::Refusal);
        assert_eq!(parse_stop_reason("new_reason"), StopReason::Other("new_reason".into()));
    }
}
