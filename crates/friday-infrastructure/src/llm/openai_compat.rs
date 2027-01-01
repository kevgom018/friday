//! Any server that speaks the OpenAI chat-completions API: Ollama, vLLM, OpenAI,
//! Gemini, LM Studio, llama.cpp's server, and more.

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use chrono::{DateTime, Local, TimeDelta, Utc};
use reqwest::header::{CONTENT_TYPE, RETRY_AFTER};
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use friday_application::ports::{ChatRequest, ChatResponse, KeySource, OnText, Provider, SecretStore, ToolSpec};
use friday_domain::Timestamp;
use friday_domain::assistant::{StopReason, TurnedDown, Usage};
use friday_domain::messages::{ContentBlock, Message, Role, text_of};
use friday_domain::models::{Lineup, NotReached, UsedUp};

use super::{CONNECT, on_this_computer};
use crate::secrets::find_key;

/// Type of the opaque block that carries a tool call's `extra_content` (Gemini puts its
/// thought signature there) from one request to the next.
pub(crate) const TOOL_CALL_EXTRA: &str = "openai_tool_call_extra";

/// How long to wait before asking a busy server again, each time.
const WAITS: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(4)];
/// A server that wants a longer pause than this has to be asked again by the user.
const PATIENCE: Duration = Duration::from_secs(10);
/// A connection that wasn't used for this long may have died with the network, and nobody would notice
/// before the request on it has waited for minutes.
const KEPT: Duration = Duration::from_secs(20);

/// What Google documents for a tool call that Gemini didn't make, such as one of the local model that stood
/// in for it. Without any signature it refuses the whole request.
const GEMINI: &str = "https://generativelanguage.googleapis.com/";
const UNSIGNED: &str = "skip_thought_signature_validator";

pub struct OpenAiCompatProvider {
    name: String,
    models: Mutex<Lineup>,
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
        is_here: bool,
        models: Lineup,
        api_key_env: Option<&str>,
        reasoning_effort: Option<String>,
        secrets: &dyn SecretStore,
    ) -> Result<Self> {
        let (api_key, key_source) = find_key(name, api_key_env, secrets);
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT)
            .timeout(Duration::from_secs(600))
            .pool_idle_timeout(KEPT);
        Ok(Self {
            name: name.into(),
            models: Mutex::new(models),
            endpoint: format!("{}/chat/completions", base_url.trim_end_matches('/')),
            api_key,
            key_source,
            reasoning_effort,
            cannot_stream: AtomicBool::new(false),
            http: match is_here {
                true => on_this_computer(http),
                false => http,
            }
            .build()?,
        })
    }
}

#[async_trait]
impl Provider for OpenAiCompatProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> String {
        self.models().current(now()).into()
    }

    fn used_up(&self) -> Vec<UsedUp> {
        self.models().used_up(now())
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
                parse_response(&whole_text(response).await?)
            };
        }
        let status = response.status();
        if !matches!(status.as_u16(), 400 | 404 | 405 | 415 | 422 | 501) {
            return Err(self.refused(status, &response.text().await.unwrap_or_default()));
        }
        // Perhaps only the streaming was wrong. If something else was, this fails the same way.
        let reply = self.whole(&body).await?;
        tracing::info!("`{}` can't stream; replies will arrive whole", self.name);
        self.cannot_stream.store(true, Ordering::Relaxed);
        Ok(reply)
    }
}

/// What came back from one model.
enum Answer {
    Response(Response),
    /// It takes no more requests today.
    UsedUp,
}

impl OpenAiCompatProvider {
    // A poisoned lock means another thread panicked while holding it. The list is still whole.
    fn models(&self) -> MutexGuard<'_, Lineup> {
        self.models.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Everything but the model, which `send` fills in.
    fn body(&self, request: &ChatRequest<'_>) -> Value {
        let mut messages = to_wire_messages(request.system, request.messages);
        if self.endpoint.starts_with(GEMINI) {
            sign_for_gemini(&mut messages);
        }
        let mut body = json!({
            "messages": messages,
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

    /// Sends a request to the model whose turn it is. A model that's used up for today refuses
    /// before it says anything, so the next one gets the same request.
    async fn send(&self, body: &Value) -> Result<Response> {
        let mut body = body.clone();
        loop {
            let model = self.model();
            body["model"] = json!(model);
            match self.send_patiently(&body).await? {
                Answer::Response(response) => {
                    if response.status().is_success() {
                        self.models().answered(&model);
                    }
                    return Ok(response);
                }
                Answer::UsedUp => {
                    let until = Timestamp::new(googles_next_day(Utc::now()));
                    let is_another_left = self.models().use_up(&model, until, now());
                    tracing::info!("`{model}` of `{}` is used up until {until}", self.name);
                    if !is_another_left {
                        return Err(self.all_used_up(until));
                    }
                }
            }
        }
    }

    fn all_used_up(&self, until: Timestamp) -> anyhow::Error {
        let models: Vec<_> = self.models().all().map(|model| format!("`{model}`")).collect();
        let advice = match models.len() {
            1 => {
                "\nTo go on with other models until then, list them with `friday settings set --fallback-models`, or in Settings."
            }
            _ => "",
        };
        anyhow!(
            "today's requests are used up for {}. They start again at {}.{advice}",
            models.join(", "),
            until.instant().with_timezone(&Local).format("%-I:%M %p")
        )
    }

    /// Asks one model, and a few times more while the server is too busy to begin a reply. Once
    /// one has begun it's never asked again, or the user would see the same words twice.
    async fn send_patiently(&self, body: &Value) -> Result<Answer> {
        let mut waits = WAITS.into_iter();
        loop {
            let response = self.send_once(body).await?;
            let status = response.status();
            if !is_busy(status) {
                return Ok(Answer::Response(response));
            }
            let asked_for = wait_in_header(&response);
            let text = response.text().await.unwrap_or_default();
            if status == StatusCode::TOO_MANY_REQUESTS && is_daily_limit(&text) {
                return Ok(Answer::UsedUp);
            }
            let Some(wait) = next_wait(waits.next(), asked_for.or_else(|| wait_in_body(&text))) else {
                return Err(self.refused(status, &text));
            };
            tracing::info!("`{}` is busy ({status}); asking again in {wait:.1?}", self.name);
            tokio::time::sleep(wait + jitter()).await;
        }
    }

    async fn send_once(&self, body: &Value) -> Result<Response> {
        let mut request = self.http.post(&self.endpoint).json(body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        request.send().await.map_err(|err| {
            // Not one that's only slow: it has the request, and may be at work on it.
            let is_lost = err.is_connect() || (err.is_request() && !err.is_timeout());
            let err = anyhow::Error::from(err).context(format!("could not reach {}", self.endpoint));
            match is_lost {
                true => NotReached(format!("{err:#}")).into(),
                false => err,
            }
        })
    }

    async fn whole(&self, body: &Value) -> Result<ChatResponse> {
        let response = self.send(body).await?;
        let status = response.status();
        if !status.is_success() {
            return Err(self.refused(status, &response.text().await.unwrap_or_default()));
        }
        parse_response(&whole_text(response).await?)
    }

    fn refused(&self, status: StatusCode, text: &str) -> anyhow::Error {
        if self.api_key.is_none() && matches!(status.as_u16(), 400 | 401 | 403) {
            return anyhow!(
                "{} returned {status} and no key is saved for `{}`: run `friday auth set {}`\n{text}",
                self.endpoint,
                self.name,
                self.name
            );
        }
        let message = format!("{} returned {status}: {text}", self.endpoint);
        // About the request itself. The others, such as "too busy", are worth another try.
        if matches!(status.as_u16(), 400 | 413 | 422) {
            return TurnedDown(message).into();
        }
        anyhow!(message)
    }
}

fn now() -> Timestamp {
    Timestamp::new(Utc::now())
}

/// Google names the allowances that are used up, such as
/// `GenerateRequestsPerDayPerProjectPerModel-FreeTier`. When one of them is for the day, it still
/// says to come back in some seconds, so its `retryDelay` means nothing then.
fn is_daily_limit(text: &str) -> bool {
    fn is_named(value: &Value) -> bool {
        match value {
            Value::Object(fields) => fields.iter().any(|(name, value)| match value.as_str() {
                Some(text) => name == "quotaId" && text.contains("PerDay"),
                None => is_named(value),
            }),
            Value::Array(items) => items.iter().any(is_named),
            _ => false,
        }
    }
    serde_json::from_str(text).is_ok_and(|error: Value| is_named(&error))
}

/// Google counts days from midnight in California: 08:00 UTC in winter. In summer it's an hour
/// earlier, and Friday goes back to the first model an hour late; that isn't worth a time zone
/// database.
fn googles_next_day(now: DateTime<Utc>) -> DateTime<Utc> {
    const MIDNIGHT: TimeDelta = TimeDelta::hours(8);
    let day = (now - MIDNIGHT).date_naive() + TimeDelta::days(1);
    day.and_time(chrono::NaiveTime::MIN).and_utc() + MIDNIGHT
}

/// Whether the same request may well work in a moment.
fn is_busy(status: StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 429 | 500 | 502 | 503 | 504 | 529)
}

/// The next wait, or `None` to give up: no tries are left, or the server asks for more patience
/// than anyone has, as when a free allowance is used up.
fn next_wait(planned: Option<Duration>, asked_for: Option<Duration>) -> Option<Duration> {
    let wait = planned?.max(asked_for.unwrap_or_default());
    (wait <= PATIENCE).then_some(wait)
}

fn wait_in_header(response: &Response) -> Option<Duration> {
    let seconds = response.headers().get(RETRY_AFTER)?.to_str().ok()?;
    seconds.trim().parse().ok().map(Duration::from_secs)
}

/// Google puts it in the error's details, as `"retryDelay": "36s"`.
fn wait_in_body(text: &str) -> Option<Duration> {
    fn find(value: &Value) -> Option<&str> {
        match value {
            Value::Object(fields) => match fields.get("retryDelay") {
                Some(delay) => delay.as_str(),
                None => fields.values().find_map(find),
            },
            Value::Array(items) => items.iter().find_map(find),
            _ => None,
        }
    }
    let error: Value = serde_json::from_str(text).ok()?;
    let seconds = find(&error)?.strip_suffix('s')?.parse().ok()?;
    Duration::try_from_secs_f64(seconds).ok()
}

/// Up to a quarter of a second, so that programs that were refused together don't come back
/// together. The clock is random enough for that.
fn jitter() -> Duration {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    Duration::from_millis(u64::from(now.subsec_micros() % 250))
}

fn is_event_stream(response: &Response) -> bool {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"))
}

/// The line broke before the reply was whole.
fn broken_off(err: reqwest::Error) -> anyhow::Error {
    let is_slow = err.is_timeout();
    let err = anyhow::Error::from(err).context("the model server stopped mid-reply");
    match is_slow {
        true => err,
        false => NotReached(format!("{err:#}")).into(),
    }
}

async fn whole_text(response: Response) -> Result<String> {
    response.text().await.map_err(broken_off)
}

/// Gemini checks the calls since the user's last message, and of each step the first one.
fn sign_for_gemini(messages: &mut [Value]) {
    let turn = messages.iter().rposition(|message| message["role"] == "user");
    for message in messages.iter_mut().skip(turn.unwrap_or_default()) {
        let Some(calls) = message.get_mut("tool_calls").and_then(Value::as_array_mut) else {
            continue;
        };
        if calls.iter().all(|call| call.get("extra_content").is_none())
            && let Some(first) = calls.first_mut()
        {
            first["extra_content"] = json!({ "google": { "thought_signature": UNSIGNED } });
        }
    }
}

/// Reads server-sent events: lines of `data: {json}`, ending with `data: [DONE]`.
async fn read_stream(mut response: Response, on_text: OnText<'_>) -> Result<ChatResponse> {
    let mut reply = StreamedReply::default();
    let mut unread: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(broken_off)? {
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
            bail!(NotReached("the model server's reply ended early".into()));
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

    /// Google refuses a call without a signature, and a local model that stood in never makes one.
    #[test]
    fn calls_of_another_model_are_marked_for_gemini() {
        let call = |id: &str| json!({"id": id, "type": "function"});
        let signed = json!({"id": "b", "extra_content": {"google": {"thought_signature": "s"}}});
        let mut messages = vec![
            json!({"role": "user", "content": "Before"}),
            json!({"role": "assistant", "tool_calls": [call("old")]}),
            json!({"role": "user", "content": "Now"}),
            json!({"role": "assistant", "tool_calls": [signed, call("c")]}),
            json!({"role": "tool", "content": "1"}),
            json!({"role": "assistant", "tool_calls": [call("d"), call("e")]}),
        ];
        let before = messages.clone();
        sign_for_gemini(&mut messages);
        assert_eq!(messages[..5], before[..5]);
        let calls = &messages[5]["tool_calls"];
        assert_eq!(calls[0]["extra_content"]["google"]["thought_signature"], UNSIGNED);
        assert!(calls[1].get("extra_content").is_none());
    }

    #[test]
    fn a_busy_server_is_asked_again_unless_the_wait_is_long() {
        let seconds = Duration::from_secs;
        assert_eq!(next_wait(Some(seconds(1)), None), Some(seconds(1)));
        assert_eq!(next_wait(Some(seconds(1)), Some(seconds(5))), Some(seconds(5)));
        assert_eq!(next_wait(Some(seconds(4)), Some(seconds(2))), Some(seconds(4)));
        assert_eq!(next_wait(Some(seconds(1)), Some(seconds(36))), None);
        assert_eq!(next_wait(None, None), None);
        for (status, busy) in [(503, true), (429, true), (400, false), (401, false), (404, false)] {
            assert_eq!(is_busy(StatusCode::from_u16(status).unwrap()), busy, "{status}");
        }
    }

    #[test]
    fn googles_wait_is_read_from_the_error() {
        let error = r#"[{"error": {"code": 429, "details": [{"@type": "x"}, {"retryDelay": "36.5s"}]}}]"#;
        assert_eq!(wait_in_body(error), Some(Duration::from_millis(36_500)));
        for nothing in ["busy", "{}", r#"{"retryDelay": "soon"}"#, r#"{"retryDelay": "-1s"}"#] {
            assert_eq!(wait_in_body(nothing), None, "{nothing}");
        }
    }

    #[test]
    fn a_used_up_day_is_told_apart_from_a_busy_minute() {
        let error = |quotas: &[&str]| {
            let violations: Vec<_> = quotas
                .iter()
                .map(|id| json!({"quotaId": id, "quotaValue": "20"}))
                .collect();
            let details = json!([{"violations": violations}, {"retryDelay": "31s"}]);
            json!([{"error": {"code": 429, "message": "PerDay", "details": details}}]).to_string()
        };
        let (day, minute) = (
            "GenerateRequestsPerDayPerProjectPerModel-FreeTier",
            "GenerateRequestsPerMinutePerProjectPerModel-FreeTier",
        );
        assert!(is_daily_limit(&error(&[day])));
        assert!(is_daily_limit(&error(&[minute, day])));
        assert!(!is_daily_limit(&error(&[minute])));
        assert!(!is_daily_limit(&error(&[])));
        assert!(!is_daily_limit("Too many requests PerDay"));
    }

    #[test]
    fn googles_day_begins_at_midnight_in_california() {
        let next = |now: &str| googles_next_day(now.parse().unwrap()).to_rfc3339();
        assert_eq!(next("2027-01-11T07:59:59Z"), "2027-01-11T08:00:00+00:00");
        assert_eq!(next("2027-01-11T08:00:00Z"), "2027-01-12T08:00:00+00:00");
        assert_eq!(next("2027-01-11T23:00:00Z"), "2027-01-12T08:00:00+00:00");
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
