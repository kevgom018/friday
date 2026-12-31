//! Google's servers for AI agents. They speak MCP over HTTP: one request for each call, and no
//! session. Only the tools that Friday's own code names are ever called; no model sees them.
//!
//! Some calls need a person's yes. Google then answers with a question instead, and the same call is
//! made again with what the person chose
//! (<https://developers.google.com/workspace/guides/mcp-elicitation>). Friday passes both on, and
//! never chooses.

use anyhow::{Context, Result, anyhow, bail};
use friday_application::ports::{Choice, Question, Reply};
use reqwest::StatusCode;
use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::accounts::api::{answer, http, too_often};
use crate::accounts::{Purpose, how_to_sign_in};

const PROTOCOL: &str = "2026-07-28";
const METHOD: &str = "tools/call";
const LARGEST_ANSWER: usize = 30 * 1024 * 1024;
/// The error of a call that a person has to confirm, for a program that said it can't ask them.
const NEEDS_CONFIRMATION: i64 = -32021;
/// The one question that Google asks.
const CHOICE: &str = "approval_choice";

/// One of the servers, and how to get in.
pub struct Server {
    pub address: String,
    pub token: String,
    /// What the user calls it, such as "Google Calendar". Its API is this and "MCP API".
    pub product: &'static str,
    pub purpose: Purpose,
}

/// What came of a call that Google may ask about.
pub enum Outcome {
    Done,
    Asks(Question),
}

/// Refusals that mean something to whoever called.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// It doesn't exist, or not any more.
    NotThere,
    /// The token isn't good any more.
    SignedOut(Purpose),
    /// The person said no.
    Declined,
    /// Programs like Friday may not do it, whatever the person says.
    Blocked,
    /// A person has to confirm it, and Friday said that she can't ask them. With the product.
    NeedsYou(&'static str),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotThere => f.write_str("Google doesn't have that any more"),
            Self::SignedOut(purpose) => {
                let how = how_to_sign_in(*purpose);
                write!(f, "Google doesn't accept Friday's sign-in any more; {how}")
            }
            Self::Declined => f.write_str("you told Google not to let Friday do that"),
            Self::Blocked => f.write_str("Google doesn't let programs like Friday do that"),
            Self::NeedsYou(product) => write!(
                f,
                "{product} wants you to confirm this yourself, so Friday didn't do it"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

/// Which refusal an error is, if it's one of these.
pub fn refusal(err: &anyhow::Error) -> Option<Refusal> {
    err.downcast_ref().copied()
}

impl Server {
    /// Calls a tool that shouldn't need anyone's yes, and says that Friday can't ask for one.
    pub async fn call<T: DeserializeOwned>(&self, tool: &str, arguments: Value) -> Result<T> {
        let params = json!({ "name": tool, "arguments": arguments });
        let mut result = self.send(tool, params, json!({})).await?;
        if result["resultType"] == "input_required" {
            return Err(anyhow!(Refusal::NeedsYou(self.product)));
        }
        let content = match result["structuredContent"].take() {
            Value::Null => text(&result).and_then(|text| serde_json::from_str(text).ok()),
            structured => Some(structured),
        };
        // Serde's messages can quote what it read.
        content
            .and_then(|content| serde_json::from_value(content).ok())
            .with_context(|| format!("{}'s answer wasn't what Friday expected", self.product))
    }

    /// Calls a tool that Google may ask about. `reply` is what the user said to its question about
    /// this same call: Google ignores it if anything else changed.
    pub async fn ask(&self, tool: &str, arguments: Value, reply: Option<&Reply>) -> Result<Outcome> {
        let mut params = json!({ "name": tool, "arguments": arguments });
        if let Some(reply) = reply {
            params["requestState"] = json!(reply.state);
            let said = match &reply.choice {
                Some(choice) => json!({ "action": "accept", "content": { CHOICE: choice } }),
                None => json!({ "action": "cancel" }),
            };
            params["inputResponses"] = json!({ CHOICE: said });
        }
        let can_ask = json!({ "elicitation": { "form": {} } });
        let result = self.send(tool, params, can_ask).await?;
        if result["resultType"] != "input_required" {
            return Ok(Outcome::Done);
        }
        let question = self.question(tool, &result);
        let question = question.with_context(|| format!("{} asked something that Friday can't show", self.product))?;
        Ok(Outcome::Asks(question))
    }

    fn question(&self, tool: &str, result: &Value) -> Option<Question> {
        let asked = result["inputRequests"].as_object()?;
        let params = &asked.get(CHOICE).filter(|_| asked.len() == 1)?["params"];
        let choice = &params["requestedSchema"]["properties"][CHOICE];
        let labels = &choice["enumNames"];
        let options = choice["enum"].as_array()?.iter().enumerate().map(|(index, value)| {
            let value = value.as_str()?.to_string();
            let label = labels[index].as_str().unwrap_or(&value).to_string();
            Some(Choice { value, label })
        });
        let options: Vec<Choice> = options.collect::<Option<_>>()?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        (!options.is_empty()).then_some(Question {
            product: self.product.into(),
            tool: tool.into(),
            message: text(&params["message"]),
            title: text(&choice["title"]),
            options,
            state: result["requestState"].as_str()?.to_string(),
        })
    }

    /// `tool` is always a name in Friday's code, so it can go in a header as it is.
    async fn send(&self, tool: &str, mut params: Value, capabilities: Value) -> Result<Value> {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": PROTOCOL,
            "io.modelcontextprotocol/clientInfo": { "name": "Friday", "version": env!("CARGO_PKG_VERSION") },
            "io.modelcontextprotocol/clientCapabilities": capabilities,
        });
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": METHOD, "params": params });
        // Following a redirect could send the token somewhere else.
        let post = http()
            .redirect(Policy::none())
            .build()?
            .post(&self.address)
            .bearer_auth(&self.token)
            .header("Accept", "application/json, text/event-stream")
            // These repeat what the body says, and MCP servers refuse a request without them.
            .header("MCP-Protocol-Version", PROTOCOL)
            .header("Mcp-Method", METHOD)
            .header("Mcp-Name", tool)
            .json(&request);
        let (status, body) = answer(post, self.product, LARGEST_ANSWER).await?;
        self.result(status, message(&body))
    }

    /// What the tool returned, or what went wrong. Google's own words can have an event or a mail in
    /// them, so they aren't passed on.
    fn result(&self, status: StatusCode, mut message: Value) -> Result<Value> {
        let product = self.product;
        if message["error"]["code"] == NEEDS_CONFIRMATION {
            return Err(anyhow!(Refusal::NeedsYou(product)));
        }
        match status {
            StatusCode::UNAUTHORIZED => return Err(anyhow!(Refusal::SignedOut(self.purpose))),
            StatusCode::FORBIDDEN => bail!(
                "{product} doesn't let Friday in. Check that the {product} MCP API is turned on in your Google Cloud \
                 project (docs/operations.md, \"Connect Google\"), or {}, and tick every box",
                how_to_sign_in(self.purpose)
            ),
            StatusCode::TOO_MANY_REQUESTS => return Err(too_often(product)),
            status if status.is_server_error() => {
                bail!("{product} isn't working right now ({status}); Friday will try again later")
            }
            status if !status.is_success() || !message["error"].is_null() => match message["error"]["code"].as_i64() {
                // Only the number: it says what's wrong, and can't quote anything.
                Some(code) => bail!("{product} refused the request ({status}, error {code})"),
                None => bail!("{product} refused the request ({status})"),
            },
            _ => {}
        }
        let result = message["result"].take();
        if result["isError"] == true {
            return Err(self.failure(&result));
        }
        if !result.is_object() {
            bail!("{product}'s answer made no sense");
        }
        Ok(result)
    }

    /// Google doesn't always say what kind of error it is, except in its text.
    fn failure(&self, result: &Value) -> anyhow::Error {
        let details = result["_meta"]["google.com/error"]["details"].as_array();
        let reasons = details.into_iter().flatten().filter_map(|one| one["reason"].as_str());
        for reason in reasons {
            match reason {
                "UserDeniedAction" => return anyhow!(Refusal::Declined),
                "AdminPolicyBlock" => return anyhow!(Refusal::Blocked),
                _ => {}
            }
        }
        let says = text(result).unwrap_or_default().to_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| says.contains(word));
        if any(&["declined the confirmation"]) {
            return anyhow!(Refusal::Declined);
        }
        if any(&["blocked third-party agents", "administrator has blocked"]) {
            return anyhow!(Refusal::Blocked);
        }
        if any(&["not found", "notfound", "404", "deleted"]) {
            return anyhow!(Refusal::NotThere);
        }
        if any(&["rate limit", "quota", "429"]) {
            return too_often(self.product);
        }
        anyhow!("{} refused the request; Friday will try again later", self.product)
    }
}

fn text(result: &Value) -> Option<&str> {
    result["content"][0]["text"].as_str()
}

/// The JSON-RPC message in an answer, which may come as an event stream.
fn message(body: &[u8]) -> Value {
    if let Ok(message) = serde_json::from_slice(body) {
        return message;
    }
    let text = String::from_utf8_lossy(body).replace("\r\n", "\n");
    let data = |event: &str| -> String {
        let lines = event.lines().filter_map(|line| line.strip_prefix("data:"));
        lines.map(|line| line.strip_prefix(' ').unwrap_or(line)).collect()
    };
    let messages = text
        .split("\n\n")
        .filter_map(|event| serde_json::from_str::<Value>(&data(event)).ok());
    // There can be notices before the answer.
    messages
        .filter(|message| message.get("result").is_some() || message.get("error").is_some())
        .last()
        .unwrap_or_default()
}
