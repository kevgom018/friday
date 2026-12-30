//! Any server that speaks the OpenAI chat-completions API: Ollama, vLLM, OpenAI,
//! Gemini, LM Studio, llama.cpp's server, and more.

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use reqwest::Response;
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

use friday_application::ports::{ChatRequest, ChatResponse, KeySource, OnText, Provider, ToolSpec};
use friday_domain::assistant::{StopReason, Usage};
use friday_domain::messages::{ContentBlock, Message, Role, text_of};

use crate::secrets;

/// Type of the opaque block that carries a tool call's `extra_content` (Gemini puts its
/// thought signature there) from one request to the next.
pub(crate) const TOOL_CALL_EXTRA: &str = "openai_tool_call_extra";

pub struct OpenAiCompatProvider {
    name: String,
    model: String,
    endpoint: String,
    api_key: Option<String>,
    key_source: KeySource,
    reasoning_effort: Option<String>,
    /// Learned from the server's answers.
    cannot_stream: AtomicBool,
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
        let from_environment = api_key_env
            .and_then(|var| std::env::var(var).ok())
            .filter(|key| !key.trim().is_empty());
        let (api_key, key_source) = match from_environment {
            Some(key) => (Some(key), KeySource::Environment),
            None => match secrets::get_or_none(name) {
                Some(key) => (Some(key), KeySource::Keychain),
                None => (None, KeySource::None),
            },
        };
        Ok(Self {
            name: name.into(),
            model: model.into(),
            endpoint: format!("{}/chat/completions", base_url.trim_end_matches('/')),
            api_key,
            key_source,
            reasoning_effort,
            cannot_stream: AtomicBool::new(false),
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

    fn key_source(&self) -> KeySource {
        self.key_source
    }

    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        self.whole(&self.body(&request)).await
    }

    /// Asks for a stream, and accepts whatever comes: some servers ignore the request and
    /// send the whole reply, and some refuse it, so then it's asked again without.
    async fn chat_streaming(&self, request: ChatRequest<'_>, on_text: OnText<'_>) -> Result<ChatResponse> {
        let body = self.body(&request);
        if self.cannot_stream.load(Ordering::Relaxed) {
            return self.whole(&body).await;
        }
        let mut streaming = body.clone();
        streaming["stream"] = json!(true);
        // Without this, usage isn't reported for streams.
        streaming["stream_options"] = json!({ "include_usage": true });
        let response = self.send(&streaming).await?;
        if response.status().is_success() {
            return if is_event_stream(&response) {
                read_stream(response, on_text).await
            } else {
                parse_response(&response.text().await?)
            };
        }
        if !matches!(response.status().as_u16(), 400 | 404 | 405 | 415 | 422 | 501) {
            return Err(self.refused(response).await);
        }
        // Perhaps only the streaming was wrong. If something else was, this fails the same way.
        let reply = self.whole(&body).await?;
        tracing::info!("`{}` can't stream; replies will arrive whole", self.name);
        self.cannot_stream.store(true, Ordering::Relaxed);
        Ok(reply)
    }
}

impl OpenAiCompatProvider {
    fn body(&self, request: &ChatRequest<'_>) -> Value {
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
        body
    }

    async fn send(&self, body: &Value) -> Result<Response> {
        let mut request = self.http.post(&self.endpoint).json(body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        request
            .send()
            .await
            .with_context(|| format!("could not reach {}", self.endpoint))
    }

    async fn whole(&self, body: &Value) -> Result<ChatResponse> {
        let response = self.send(body).await?;
        if !response.status().is_success() {
            return Err(self.refused(response).await);
        }
        parse_response(&response.text().await?)
    }

    async fn refused(&self, response: Response) -> anyhow::Error {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if self.api_key.is_none() && matches!(status.as_u16(), 400 | 401 | 403) {
            return anyhow!(
                "{} returned {status} and no key is saved for `{}`: run `friday auth set {}`\n{text}",
                self.endpoint,
                self.name,
                self.name
            );
        }
        anyhow!("{} returned {status}: {text}", self.endpoint)
    }
}

fn is_event_stream(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

/// Reads server-sent events: lines of `data: {json}`, ending with `data: [DONE]`.
async fn read_stream(mut response: Response, on_text: OnText<'_>) -> Result<ChatResponse> {
    let mut reply = StreamedReply::default();
    let mut unread: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.context("the model server stopped mid-reply")? {
        unread.extend_from_slice(&chunk);
        // A chunk can end anywhere, even inside a letter, so only whole lines are read.
        while let Some(end) = unread.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = unread.drain(..=end).collect();
            reply.line(&String::from_utf8_lossy(&line), on_text)?;
        }
    }
    reply.line(&String::from_utf8_lossy(&unread), on_text)?;
    reply.finish()
}

/// A reply put back together from its pieces.
#[derive(Default)]
struct StreamedReply {
    text: String,
    /// With the index the server gave each call.
    calls: Vec<(u64, WireToolCall)>,
    finish_reason: Option<String>,
    usage: Option<WireUsage>,
    done: bool,
}

impl StreamedReply {
    fn line(&mut self, line: &str, on_text: OnText<'_>) -> Result<()> {
        // Other lines are comments, blank or fields this API doesn't use.
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            return Ok(());
        };
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let chunk: WireChunk = serde_json::from_str(data).context("unexpected data from the model server")?;
        if let Some(error) = chunk.error {
            bail!("the model server stopped with an error: {error}");
        }
        // The last chunk may have only the usage.
        if chunk.usage.is_some() {
            self.usage = chunk.usage;
        }
        let Some(choice) = chunk.choices.into_iter().next() else {
            return Ok(());
        };
        if choice.finish_reason.is_some() {
            self.finish_reason = choice.finish_reason;
        }
        if let Some(text) = choice.delta.content.filter(|text| !text.is_empty()) {
            on_text(&text);
            self.text.push_str(&text);
        }
        for call in choice.delta.tool_calls.unwrap_or_default() {
            self.tool_call(call);
        }
        Ok(())
    }

    /// A call's id and name come first, then its arguments bit by bit. Gemini sends whole
    /// calls instead, all with the same index, so a new id also means a new call.
    fn tool_call(&mut self, piece: WireCallPiece) {
        let index = piece.index.unwrap_or(0);
        let continues = self
            .calls
            .iter_mut()
            .rev()
            .find(|(known, call)| *known == index && (piece.id.is_none() || piece.id == call.id));
        let WireFunctionPiece { name, arguments } = piece.function.unwrap_or_default();
        match continues {
            Some((_, call)) => {
                if let (Value::String(so_far), Value::String(more)) = (&mut call.function.arguments, arguments) {
                    so_far.push_str(&more);
                }
                if call.extra_content.is_none() {
                    call.extra_content = piece.extra_content;
                }
            }
            None => self.calls.push((
                index,
                WireToolCall {
                    id: piece.id,
                    function: WireFunction {
                        name: name.unwrap_or_default(),
                        arguments: match arguments {
                            Value::Null => Value::String(String::new()),
                            other => other,
                        },
                    },
                    extra_content: piece.extra_content,
                },
            )),
        }
    }

    fn finish(self) -> Result<ChatResponse> {
        // Without either, the connection was cut: half an answer must not pass for a whole one.
        if !self.done && self.finish_reason.is_none() {
            bail!("the model server's reply ended early");
        }
        let calls = self.calls.into_iter().map(|(_, call)| call).collect();
        Ok(assemble(
            Some(self.text),
            calls,
            self.finish_reason.as_deref(),
            self.usage,
        ))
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

/// One event of a stream.
#[derive(Deserialize)]
struct WireChunk {
    #[serde(default)]
    choices: Vec<WireChunkChoice>,
    #[serde(default)]
    usage: Option<WireUsage>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Deserialize)]
struct WireChunkChoice {
    #[serde(default)]
    delta: WireDelta,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct WireDelta {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<WireCallPiece>>,
}

#[derive(Deserialize)]
struct WireCallPiece {
    #[serde(default)]
    index: Option<u64>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    function: Option<WireFunctionPiece>,
    #[serde(default)]
    extra_content: Option<Value>,
}

#[derive(Deserialize, Default)]
struct WireFunctionPiece {
    #[serde(default)]
    name: Option<String>,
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

    Ok(assemble(
        choice.message.content,
        choice.message.tool_calls.unwrap_or_default(),
        choice.finish_reason.as_deref(),
        response.usage,
    ))
}

/// The same reply whether it came whole or in pieces.
fn assemble(
    text: Option<String>,
    calls: Vec<WireToolCall>,
    finish_reason: Option<&str>,
    usage: Option<WireUsage>,
) -> ChatResponse {
    let mut content = Vec::new();
    if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
        content.push(ContentBlock::Text { text });
    }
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
        match finish_reason {
            Some("stop") | None => StopReason::EndTurn,
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            Some(other) => StopReason::Other(other.into()),
        }
    };
    let usage = usage
        .map(|usage| Usage {
            input_tokens: usage.prompt_tokens,
            output_tokens: usage.completion_tokens,
        })
        .unwrap_or_default();
    ChatResponse {
        content,
        stop_reason,
        usage,
    }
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

    fn streamed(events: &[&str]) -> (Vec<String>, Result<ChatResponse>) {
        let pieces = std::sync::Mutex::new(Vec::new());
        let on_text = |piece: &str| pieces.lock().unwrap().push(piece.to_string());
        let mut reply = StreamedReply::default();
        let read = events.iter().try_for_each(|line| reply.line(line, &on_text));
        let result = read.and_then(|()| reply.finish());
        (pieces.into_inner().unwrap(), result)
    }

    #[test]
    fn a_streamed_answer_is_put_back_together() {
        let (pieces, reply) = streamed(&[
            ": a comment",
            r#"data: {"choices": [{"delta": {"role": "assistant", "content": ""}}]}"#,
            r#"data: {"choices": [{"delta": {"content": "Hel"}}]}"#,
            "",
            r#"data: {"choices": [{"delta": {"content": "lo"}, "finish_reason": "stop"}]}"#,
            r#"data: {"choices": [], "usage": {"prompt_tokens": 7, "completion_tokens": 2}}"#,
            "data: [DONE]",
        ]);
        let reply = reply.unwrap();
        assert_eq!(pieces, ["Hel", "lo"]);
        assert_eq!(text_of(&reply.content), "Hello");
        assert_eq!((reply.stop_reason, reply.usage.output_tokens), (StopReason::EndTurn, 2));
    }

    #[test]
    fn streamed_tool_calls_arrive_in_bits_or_whole() {
        let (_, bits) = streamed(&[
            r#"data: {"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "a", "function": {"name": "save_note", "arguments": ""}}]}}]}"#,
            r#"data: {"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "{\"text\":"}}]}}]}"#,
            r#"data: {"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "\"hi\"}"}}]}}]}"#,
            r#"data: {"choices": [{"delta": {"tool_calls": [{"index": 1, "id": "b", "function": {"name": "read_notes"}}]}, "finish_reason": "tool_calls"}]}"#,
        ]);
        let call = |id: &str, name: &str, input| ContentBlock::ToolUse {
            id: id.into(),
            name: name.into(),
            input,
        };
        let bits = bits.unwrap();
        assert_eq!(bits.stop_reason, StopReason::ToolUse);
        assert_eq!(
            bits.content,
            [
                call("a", "save_note", json!({"text": "hi"})),
                call("b", "read_notes", json!({}))
            ]
        );
        // Gemini: whole calls that share an index, each with its thought signature.
        let (_, whole) = streamed(&[
            r#"data: {"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "a", "function": {"name": "x", "arguments": "{}"}, "extra_content": {"google": 1}}]}}]}"#,
            r#"data: {"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "b", "function": {"name": "y", "arguments": "{}"}}]}, "finish_reason": "stop"}]}"#,
        ]);
        let whole = whole.unwrap().content;
        assert!(matches!(&whole[0], ContentBlock::Opaque(extra) if extra["tool_call_id"] == "a"));
        assert_eq!(whole[1..], [call("a", "x", json!({})), call("b", "y", json!({}))]);
    }

    #[test]
    fn a_stream_that_breaks_is_an_error() {
        let half = r#"data: {"choices": [{"delta": {"content": "Hel"}}]}"#;
        assert!(streamed(&[half]).1.is_err());
        let failed = r#"data: {"error": {"message": "overloaded"}}"#;
        assert!(
            streamed(&[half, failed])
                .1
                .unwrap_err()
                .to_string()
                .contains("overloaded")
        );
    }
}
