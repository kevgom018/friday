//! The agent loop: send the conversation to the model, run the tools it asks for,
//! send the results back, and repeat until it answers.

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::AssistantConfig;
use crate::llm::{ChatRequest, ContentBlock, Message, Provider, StopReason, Usage};
use crate::tools::ToolRegistry;

/// What happens during a turn, for the client to show or speak.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    Text(String),
    ToolStarted { name: String, input: Value },
    ToolFinished { name: String, ok: bool },
    Usage(Usage),
}

/// How a turn talks to whoever started it: a terminal, a socket, later a voice loop.
#[async_trait]
pub trait TurnIo: Send {
    async fn event(&mut self, event: AgentEvent) -> Result<()>;

    /// Asks the user whether `tool` may run with `input`.
    async fn confirm(&mut self, tool: &str, input: &Value) -> Result<bool>;
}

/// One conversation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone)]
pub struct AgentSettings {
    pub assistant_name: String,
    pub user_name: Option<String>,
    pub persona: Option<String>,
    pub max_tokens: u32,
    pub max_steps: usize,
    pub history_messages: usize,
}

impl From<&AssistantConfig> for AgentSettings {
    fn from(config: &AssistantConfig) -> Self {
        Self {
            assistant_name: config.name.clone(),
            user_name: config.user_name.clone(),
            persona: config.persona.clone(),
            max_tokens: config.max_tokens,
            max_steps: config.max_steps,
            history_messages: config.history_messages,
        }
    }
}

pub struct Agent {
    provider: Arc<dyn Provider>,
    tools: ToolRegistry,
    settings: AgentSettings,
    system_prompt: String,
}

impl Agent {
    pub fn new(provider: Arc<dyn Provider>, tools: ToolRegistry, settings: AgentSettings) -> Self {
        let system_prompt = system_prompt(&settings);
        Self {
            provider,
            tools,
            settings,
            system_prompt,
        }
    }

    pub fn provider(&self) -> &dyn Provider {
        self.provider.as_ref()
    }

    /// Runs one user request to completion and returns everything the assistant said.
    /// If the turn fails, the session is left as it was before the turn.
    pub async fn run_turn(&self, session: &mut Session, user_text: &str, io: &mut dyn TurnIo) -> Result<String> {
        if session.messages.len() > self.settings.history_messages {
            // Start over rather than cut the history: editing a conversation the model
            // has thought about can break the provider's checks. Long-term memory
            // (Phase 2) carries facts across conversations.
            tracing::info!(
                "conversation reached {} messages; starting a new one",
                session.messages.len()
            );
            session.messages.clear();
        }
        let start = session.messages.len();
        let result = self.run_steps(session, user_text, io).await;
        if result.is_err() {
            session.messages.truncate(start);
        }
        result
    }

    async fn run_steps(&self, session: &mut Session, user_text: &str, io: &mut dyn TurnIo) -> Result<String> {
        // The time goes in the user message, not the system prompt, so the system
        // prompt stays byte-identical across requests and can be cached.
        let context = format!(
            "<context>Local time: {}</context>",
            Local::now().format("%A, %B %-d, %Y, %H:%M (UTC%:z)")
        );
        session.messages.push(Message::user(vec![
            ContentBlock::Text { text: context },
            ContentBlock::Text {
                text: user_text.to_string(),
            },
        ]));

        let tools = self.tools.specs();
        let mut said = Vec::new();

        for _ in 0..self.settings.max_steps {
            let response = self
                .provider
                .chat(ChatRequest {
                    system: &self.system_prompt,
                    messages: &session.messages,
                    tools: &tools,
                    max_tokens: self.settings.max_tokens,
                })
                .await?;
            io.event(AgentEvent::Usage(response.usage)).await?;

            let mut content = response.content;
            // The Claude API rejects empty text blocks in a request.
            content.retain(|block| !matches!(block, ContentBlock::Text { text } if text.trim().is_empty()));
            for block in &content {
                if let ContentBlock::Text { text } = block {
                    io.event(AgentEvent::Text(text.clone())).await?;
                    said.push(text.clone());
                }
            }

            match response.stop_reason {
                StopReason::ToolUse => {
                    let calls: Vec<(String, String, Value)> = content
                        .iter()
                        .filter_map(|block| match block {
                            ContentBlock::ToolUse { id, name, input } => {
                                Some((id.clone(), name.clone(), input.clone()))
                            }
                            _ => None,
                        })
                        .collect();
                    session.messages.push(Message::assistant(content));
                    // Every call needs a result, and all results go back in one message.
                    let mut results = Vec::with_capacity(calls.len());
                    for (id, name, input) in calls {
                        results.push(self.run_tool(id, &name, input, io).await?);
                    }
                    session.messages.push(Message::user(results));
                }
                StopReason::PauseTurn => session.messages.push(Message::assistant(content)),
                StopReason::EndTurn | StopReason::Other(_) => {
                    if !content.is_empty() {
                        session.messages.push(Message::assistant(content));
                    }
                    return Ok(said.join("\n"));
                }
                // A reply cut off mid tool call, or a refusal, must not go into the history.
                StopReason::MaxTokens => bail!("the reply was cut off at max_tokens ({})", self.settings.max_tokens),
                StopReason::Refusal => bail!("the model declined this request"),
            }
        }
        bail!("no final answer after {} steps", self.settings.max_steps)
    }

    async fn run_tool(&self, id: String, name: &str, input: Value, io: &mut dyn TurnIo) -> Result<ContentBlock> {
        let result = |content: String, is_error: bool| ContentBlock::ToolResult {
            tool_use_id: id.clone(),
            content,
            is_error,
        };
        let Some(tool) = self.tools.get(name) else {
            return Ok(result(format!("Unknown tool: {name}"), true));
        };
        if tool.needs_confirmation() && !io.confirm(name, &input).await? {
            return Ok(result("The user declined this action.".into(), true));
        }
        io.event(AgentEvent::ToolStarted {
            name: name.into(),
            input: input.clone(),
        })
        .await?;
        let outcome = tool.call(input).await;
        io.event(AgentEvent::ToolFinished {
            name: name.into(),
            ok: outcome.is_ok(),
        })
        .await?;
        Ok(match outcome {
            Ok(output) => result(output, false),
            Err(err) => result(format!("{err:#}"), true),
        })
    }
}

fn system_prompt(settings: &AgentSettings) -> String {
    let name = &settings.assistant_name;
    let user = settings.user_name.as_deref().unwrap_or("the user");
    let mut prompt = format!(
        "You are {name}, a personal AI assistant that runs on {user}'s computers. \
You are calm, quick, warm and practical, with a dry sense of humor used sparingly.

Your purpose is to help {user} turn goals into concrete next actions: what is due, \
what to do today, how to prepare for exams and deadlines given their schedule and routine.

How you work:
- Your replies may be spoken aloud. Keep them short and conversational; avoid tables \
and heavy formatting unless asked.
- Use your tools to look things up instead of guessing. If a tool fails, say what \
happened and suggest a next step.
- Tools that change things (send, delete, book, write) ask {user} for approval first. \
If {user} declines, accept it and offer an alternative.
- If you don't have access to something yet, such as email, the calendar or Moodle, \
say so plainly instead of pretending.
- Each user message starts with a <context> block from Friday's runtime with the \
local time. Use it; don't repeat it back."
    );
    if let Some(persona) = &settings.persona {
        prompt.push_str("\n\nAdditional instructions from ");
        prompt.push_str(user);
        prompt.push_str(":\n");
        prompt.push_str(persona);
    }
    prompt
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::llm::{ChatResponse, ToolSpec};
    use crate::tools::Tool;

    /// Replays scripted responses and records each request's messages.
    struct ScriptedProvider {
        responses: Mutex<VecDeque<ChatResponse>>,
        requests: Mutex<Vec<Vec<Message>>>,
    }

    impl ScriptedProvider {
        fn new(responses: Vec<ChatResponse>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses.into()),
                requests: Mutex::new(Vec::new()),
            })
        }
    }

    #[async_trait]
    impl Provider for ScriptedProvider {
        fn name(&self) -> &str {
            "scripted"
        }
        fn model(&self) -> &str {
            "test"
        }
        async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
            self.requests.lock().unwrap().push(request.messages.to_vec());
            match self.responses.lock().unwrap().pop_front() {
                Some(response) => Ok(response),
                None => bail!("script ran out"),
            }
        }
    }

    struct Echo {
        confirm: bool,
    }

    #[async_trait]
    impl Tool for Echo {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "echo".into(),
                description: "Echo".into(),
                input_schema: json!({"type": "object"}),
            }
        }
        fn needs_confirmation(&self) -> bool {
            self.confirm
        }
        async fn call(&self, input: Value) -> Result<String> {
            Ok(input["text"].as_str().unwrap_or_default().to_uppercase())
        }
    }

    struct TestIo {
        approve: bool,
        events: Vec<AgentEvent>,
        asked: usize,
    }

    #[async_trait]
    impl TurnIo for TestIo {
        async fn event(&mut self, event: AgentEvent) -> Result<()> {
            self.events.push(event);
            Ok(())
        }
        async fn confirm(&mut self, _tool: &str, _input: &Value) -> Result<bool> {
            self.asked += 1;
            Ok(self.approve)
        }
    }

    fn text(text: &str) -> ContentBlock {
        ContentBlock::Text { text: text.into() }
    }

    fn tool_call_then_answer() -> Vec<ChatResponse> {
        vec![
            ChatResponse {
                content: vec![
                    text("Let me check."),
                    ContentBlock::ToolUse {
                        id: "t1".into(),
                        name: "echo".into(),
                        input: json!({"text": "hi"}),
                    },
                ],
                stop_reason: StopReason::ToolUse,
                usage: Usage::default(),
            },
            ChatResponse {
                content: vec![text("It says HI.")],
                stop_reason: StopReason::EndTurn,
                usage: Usage::default(),
            },
        ]
    }

    fn agent(provider: Arc<ScriptedProvider>, confirm: bool) -> Agent {
        let mut tools = ToolRegistry::new();
        tools.register(Echo { confirm });
        let settings = AgentSettings::from(&AssistantConfig::default());
        Agent::new(provider, tools, settings)
    }

    #[tokio::test]
    async fn runs_a_tool_and_answers() {
        let provider = ScriptedProvider::new(tool_call_then_answer());
        let agent = agent(provider.clone(), false);
        let mut session = Session::default();
        let mut io = TestIo {
            approve: true,
            events: vec![],
            asked: 0,
        };

        let said = agent.run_turn(&mut session, "echo hi", &mut io).await.unwrap();

        assert_eq!(said, "Let me check.\nIt says HI.");
        assert_eq!(io.asked, 0);
        // user, assistant(tool_use), user(tool_result), assistant(answer)
        assert_eq!(session.messages.len(), 4);
        assert_eq!(
            session.messages[2].content,
            vec![ContentBlock::ToolResult {
                tool_use_id: "t1".into(),
                content: "HI".into(),
                is_error: false
            }]
        );
        // The second request carried the tool result.
        assert_eq!(provider.requests.lock().unwrap()[1].len(), 3);
        assert!(io.events.contains(&AgentEvent::ToolFinished {
            name: "echo".into(),
            ok: true
        }));
    }

    #[tokio::test]
    async fn declined_tools_do_not_run() {
        let provider = ScriptedProvider::new(tool_call_then_answer());
        let agent = agent(provider, true);
        let mut session = Session::default();
        let mut io = TestIo {
            approve: false,
            events: vec![],
            asked: 0,
        };

        agent.run_turn(&mut session, "echo hi", &mut io).await.unwrap();

        assert_eq!(io.asked, 1);
        assert!(matches!(
            &session.messages[2].content[0],
            ContentBlock::ToolResult { is_error: true, content, .. } if content.contains("declined")
        ));
        assert!(
            !io.events
                .iter()
                .any(|event| matches!(event, AgentEvent::ToolStarted { .. }))
        );
    }

    #[tokio::test]
    async fn failed_turn_leaves_the_session_untouched() {
        // The script runs out after the tool call, so the second request fails.
        let provider = ScriptedProvider::new(tool_call_then_answer().into_iter().take(1).collect());
        let agent = agent(provider, false);
        let mut session = Session::default();
        let mut io = TestIo {
            approve: true,
            events: vec![],
            asked: 0,
        };

        assert!(agent.run_turn(&mut session, "echo hi", &mut io).await.is_err());
        assert!(session.messages.is_empty());
    }

    #[tokio::test]
    async fn unknown_tools_get_an_error_result() {
        let provider = ScriptedProvider::new(vec![
            ChatResponse {
                content: vec![ContentBlock::ToolUse {
                    id: "t1".into(),
                    name: "nope".into(),
                    input: json!({}),
                }],
                stop_reason: StopReason::ToolUse,
                usage: Usage::default(),
            },
            ChatResponse {
                content: vec![text("Sorry.")],
                stop_reason: StopReason::EndTurn,
                usage: Usage::default(),
            },
        ]);
        let agent = agent(provider, false);
        let mut session = Session::default();
        let mut io = TestIo {
            approve: true,
            events: vec![],
            asked: 0,
        };

        agent.run_turn(&mut session, "do it", &mut io).await.unwrap();
        assert!(matches!(
            &session.messages[2].content[0],
            ContentBlock::ToolResult { is_error: true, .. }
        ));
    }
}
