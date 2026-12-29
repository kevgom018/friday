//! Any server that speaks the OpenAI chat-completions API: Ollama, vLLM, OpenAI,
//! Gemini, LM Studio, llama.cpp's server, and more.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

use super::{ChatRequest, ChatResponse, ContentBlock, Message, Provider, Role, StopReason, ToolSpec, Usage, text_of};
use crate::secrets;

/// Type of the opaque block that carries a tool call's `extra_content` (Gemini puts its
/// thought signature there) from one request to the next.
pub(crate) const TOOL_CALL_EXTRA: &str = "openai_tool_call_extra";

pub struct OpenAiCompatProvider {
    name: String,
    model: String,
    endpoint: String,
    api_key: Option<String>,
    reasoning_effort: Option<String>,
    http: reqwest::Client,
}

impl OpenAiCompatProvider {
    /// The key, if any, comes from the environment variable named in the config,
    /// else from the keychain (`friday auth set <name>`). Local servers usually need none.
    pub fn new(
        name: &str,
        base_url: &str,
        model: &str,
        api_key_env: Option<&str>,
        reasoning_effort: Option<String>,
    ) -> Result<Self> {
        let api_key = api_key_env
            .and_then(|var| std::env::var(var).ok())
            .filter(|key| !key.trim().is_empty())
            .or_else(|| secrets::get_or_none(name));
        Ok(Self {
            name: name.into(),
            model: model.into(),
            endpoint: format!("{}/chat/completions", base_url.trim_end_matches('/')),
            api_key,
            reasoning_effort,
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(600))
                .build()?,
        })
    }
}

#[async_trait]
impl Provider for OpenAiCompatProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        let mut body = json!({
            "model": self.model,
            "messages": to_wire_messages(request.system, request.messages),
            "max_tokens": request.max_tokens,
        });
        if !request.tools.is_empty() {
            body["tools"] = to_wire_tools(request.tools);
        }
        if let Some(effort) = &self.reasoning_effort {
            body["reasoning_effort"] = json!(effort);
        }

        let mut http_request = self.http.post(&self.endpoint).json(&body);
        if let Some(key) = &self.api_key {
            http_request = http_request.bearer_auth(key);
        }
        let response = http_request
            .send()
            .await
            .with_context(|| format!("could not reach {}", self.endpoint))?;
        let status = response.status();
        let text = response.text().await?;
        if !status.is_success() {
            if self.api_key.is_none() && matches!(status.as_u16(), 400 | 401 | 403) {
                bail!(
                    "{} returned {status} and no key is saved for `{}`: run `friday auth set {}`\n{text}",
                    self.endpoint,
                    self.name,
                    self.name
                );
            }
            bail!("{} returned {status}: {text}", self.endpoint);
        }
        parse_response(&text)
    }
}

/// Converts the conversation to chat-completions messages. Tool results become
/// `tool` messages; provider-specific blocks from other providers are skipped.
pub(crate) fn to_wire_messages(system: &str, messages: &[Message]) -> Vec<Value> {
    let mut wire = vec![json!({ "role": "system", "content": system })];
    for message in messages {
        match message.role {
            Role::User => {
                let mut texts = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            is_error,
                        } => {
                            let content = if *is_error {
                                format!("ERROR: {content}")
                            } else {
                                content.clone()
                            };
                            wire.push(json!({ "role": "tool", "tool_call_id": tool_use_id, "content": content }));
                        }
                        ContentBlock::Text { text } => texts.push(text.as_str()),
                        _ => {}
                    }
                }
                if !texts.is_empty() {
                    wire.push(json!({ "role": "user", "content": texts.join("\n") }));
                }
            }
            Role::Assistant => {
                let text = text_of(&message.content);
                let extras: HashMap<&str, &Value> = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Opaque(value) if value["type"] == TOOL_CALL_EXTRA => {
                            Some((value["tool_call_id"].as_str()?, &value["extra_content"]))
                        }
                        _ => None,
                    })
                    .collect();
                let calls: Vec<Value> = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolUse { id, name, input } => {
                            let mut call = json!({
                                "id": id,
                                "type": "function",
                                "function": { "name": name, "arguments": input.to_string() },
                            });
                            if let Some(extra) = extras.get(id.as_str()) {
                                call["extra_content"] = (*extra).clone();
                            }
                            Some(call)
                        }
                        _ => None,
                    })
                    .collect();
                let mut entry = json!({
                    "role": "assistant",
                    "content": if text.is_empty() { Value::Null } else { Value::String(text) },
                });
                if !calls.is_empty() {
                    entry["tool_calls"] = Value::Array(calls);
                }
                wire.push(entry);
            }
        }
    }
    wire
}

fn to_wire_tools(tools: &[ToolSpec]) -> Value {
    tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.input_schema,
                },
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct WireResponse {
    choices: Vec<WireChoice>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
struct WireChoice {
    message: WireMessage,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct WireMessage {
    content: Option<String>,
    tool_calls: Option<Vec<WireToolCall>>,
}

#[derive(Deserialize)]
struct WireToolCall {
    id: Option<String>,
    function: WireFunction,
    /// Provider-specific data, such as Gemini's thought signature, which must be sent back.
    #[serde(default)]
    extra_content: Option<Value>,
}

#[derive(Deserialize)]
struct WireFunction {
    name: String,
    /// Usually a JSON string; some servers send an object.
    #[serde(default)]
    arguments: Value,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

pub(crate) fn parse_response(text: &str) -> Result<ChatResponse> {
    let response: WireResponse = serde_json::from_str(text).context("unexpected response from the model server")?;
    let Some(choice) = response.choices.into_iter().next() else {
        bail!("the model server returned no choices");
    };

    let mut content = Vec::new();
    if let Some(text) = choice.message.content.filter(|text| !text.trim().is_empty()) {
        content.push(ContentBlock::Text { text });
    }
    let calls = choice.message.tool_calls.unwrap_or_default();
    let has_calls = !calls.is_empty();
    for (index, call) in calls.into_iter().enumerate() {
        let id = call.id.unwrap_or_else(|| format!("call_{index}"));
        if let Some(extra) = call.extra_content {
            content.push(ContentBlock::Opaque(
                json!({ "type": TOOL_CALL_EXTRA, "tool_call_id": id, "extra_content": extra }),
            ));
        }
        content.push(ContentBlock::ToolUse {
            id,
            name: call.function.name,
            input: parse_arguments(call.function.arguments),
        });
    }

    let stop_reason = if has_calls {
        StopReason::ToolUse
    } else {
        match choice.finish_reason.as_deref() {
            Some("stop") | None => StopReason::EndTurn,
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            Some(other) => StopReason::Other(other.into()),
        }
    };
    let usage = response
        .usage
        .map(|usage| Usage {
            input_tokens: usage.prompt_tokens,
            output_tokens: usage.completion_tokens,
        })
        .unwrap_or_default();

    Ok(ChatResponse {
        content,
        stop_reason,
        usage,
    })
}

fn parse_arguments(arguments: Value) -> Value {
    match arguments {
        Value::String(text) if text.trim().is_empty() => json!({}),
        Value::String(text) => serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text })),
        Value::Null => json!({}),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_round_trip_maps_to_openai_shape() {
        let messages = vec![
            Message::user(vec![ContentBlock::Text {
                text: "What time is it?".into(),
            }]),
            Message::assistant(vec![
                ContentBlock::Opaque(json!({"type": "thinking", "thinking": ""})),
                ContentBlock::ToolUse {
                    id: "call_0".into(),
                    name: "get_current_time".into(),
                    input: json!({}),
                },
            ]),
            Message::user(vec![ContentBlock::ToolResult {
                tool_use_id: "call_0".into(),
                content: "10:00".into(),
                is_error: false,
            }]),
        ];
        let wire = to_wire_messages("sys", &messages);
        assert_eq!(wire.len(), 4);
        assert_eq!(wire[0], json!({"role": "system", "content": "sys"}));
        assert_eq!(wire[1], json!({"role": "user", "content": "What time is it?"}));
        assert_eq!(wire[2]["content"], Value::Null);
        assert_eq!(wire[2]["tool_calls"][0]["function"]["name"], "get_current_time");
        assert_eq!(wire[2]["tool_calls"][0]["function"]["arguments"], "{}");
        assert_eq!(
            wire[3],
            json!({"role": "tool", "tool_call_id": "call_0", "content": "10:00"})
        );
    }

    #[test]
    fn parses_tool_calls_with_string_or_object_arguments() {
        let reply = r#"{
            "choices": [{
                "message": {"content": "", "tool_calls": [
                    {"id": "a", "type": "function", "function": {"name": "save_note", "arguments": "{\"text\":\"hi\"}"}},
                    {"type": "function", "function": {"name": "read_notes", "arguments": {"limit": 3}}}
                ]},
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        }"#;
        let response = parse_response(reply).unwrap();
        assert_eq!(response.stop_reason, StopReason::ToolUse);
        assert_eq!(response.usage.output_tokens, 5);
        assert_eq!(
            response.content,
            vec![
                ContentBlock::ToolUse {
                    id: "a".into(),
                    name: "save_note".into(),
                    input: json!({"text": "hi"})
                },
                ContentBlock::ToolUse {
                    id: "call_1".into(),
                    name: "read_notes".into(),
                    input: json!({"limit": 3})
                },
            ]
        );
    }

    #[test]
    fn gemini_thought_signatures_are_sent_back() {
        let reply = r#"{
            "choices": [{
                "message": {"role": "assistant", "tool_calls": [{
                    "id": "function-call-1", "type": "function",
                    "function": {"name": "get_current_time", "arguments": "{}"},
                    "extra_content": {"google": {"thought_signature": "c2ln"}}
                }]},
                "finish_reason": "stop"
            }]
        }"#;
        let response = parse_response(reply).unwrap();
        assert_eq!(response.stop_reason, StopReason::ToolUse);

        let messages = vec![
            Message::user(vec![ContentBlock::Text { text: "Time?".into() }]),
            Message::assistant(response.content),
        ];
        let wire = to_wire_messages("sys", &messages);
        let call = &wire[2]["tool_calls"][0];
        assert_eq!(call["id"], "function-call-1");
        assert_eq!(call["extra_content"], json!({"google": {"thought_signature": "c2ln"}}));
        assert_eq!(wire[2]["tool_calls"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn plain_answer_ends_the_turn() {
        let reply = r#"{"choices": [{"message": {"content": "Hello", "tool_calls": null}, "finish_reason": "stop"}]}"#;
        let response = parse_response(reply).unwrap();
        assert_eq!(response.stop_reason, StopReason::EndTurn);
        assert_eq!(text_of(&response.content), "Hello");
    }
}
