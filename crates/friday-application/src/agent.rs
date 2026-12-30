//! The agent loop: send the conversation to the model, run the tools it asks for,
//! send the results back, and repeat until it answers.

use std::sync::Arc;

use anyhow::{Result, bail};
use chrono::Local;
use friday_domain::approvals::{Approval, Decision};
use friday_domain::assistant::{FinishedTurn, NextStep, ToolCall, Turn, Usage};
use friday_domain::audit::{AuditLog, AuditOutcome, ToolRecord};
use friday_domain::conversations::ConversationId;
use friday_domain::messages::{ContentBlock, Message, RUNTIME_CONTEXT_TAG};
use friday_domain::settings::AssistantSettings;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::approvals::ApprovalService;
use crate::ports::{ChatRequest, Clock, Provider, ToolRegistry};

/// What happens during a turn, for clients to show or speak.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    /// A piece of the `Text` that will follow, when the provider can stream.
    TextDelta(String),
    /// A whole block of text. It replaces the pieces since the last one.
    Text(String),
    ToolStarted {
        name: String,
        input: Value,
    },
    ToolFinished {
        name: String,
        ok: bool,
    },
    /// Friday is waiting for a yes or no.
    ApprovalRequested(Approval),
    /// Answered, or withdrawn (`None`) because the turn was stopped.
    ApprovalResolved {
        approval: Approval,
        decision: Option<Decision>,
    },
    Usage(Usage),
}

/// Watches a turn as it happens. It can't slow the turn down or fail it, so a client that
/// goes away doesn't affect the work.
pub trait TurnObserver: Send + Sync {
    fn event(&self, event: AgentEvent);
}

/// The error a stopped turn ends with, so callers can tell it from a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the turn was stopped; nothing was saved")
    }
}

impl std::error::Error for Stopped {}

pub struct Agent {
    provider: Arc<dyn Provider>,
    tools: ToolRegistry,
    settings: AssistantSettings,
    system_prompt: String,
    approvals: Arc<ApprovalService>,
    audit: Arc<dyn AuditLog>,
    clock: Arc<dyn Clock>,
}

impl Agent {
    pub fn new(
        provider: Arc<dyn Provider>,
        tools: ToolRegistry,
        settings: AssistantSettings,
        approvals: Arc<ApprovalService>,
        audit: Arc<dyn AuditLog>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            provider,
            tools,
            system_prompt: system_prompt(&settings),
            settings,
            approvals,
            audit,
            clock,
        }
    }

    pub fn provider(&self) -> &dyn Provider {
        self.provider.as_ref()
    }

    /// Past this many messages, the model's context restarts.
    pub fn history_messages(&self) -> usize {
        self.settings.history_messages
    }

    /// Runs one user request to completion. `context` is what the model already sees of the
    /// conversation. Nothing is saved here: the caller records the finished turn.
    ///
    /// `stop` is checked while waiting for the model or for an approval, but never in the
    /// middle of a tool, so a side effect always ends up in the audit log.
    pub async fn run(
        &self,
        conversation: ConversationId,
        context: Vec<Message>,
        user_text: &str,
        observer: &dyn TurnObserver,
        stop: &CancellationToken,
    ) -> Result<FinishedTurn> {
        // The time goes in the user message, not the system prompt, so the system
        // prompt stays byte-identical across requests and can be cached.
        let runtime = format!(
            "{RUNTIME_CONTEXT_TAG}Local time: {}</context>",
            Local::now().format("%A, %B %-d, %Y, %H:%M (UTC%:z)")
        );
        let mut turn = Turn::begin(context, runtime, user_text, self.settings.max_steps);
        let tools = self.tools.specs();
        let on_text = |piece: &str| observer.event(AgentEvent::TextDelta(piece.to_string()));
        loop {
            turn.take_step()?;
            let request = ChatRequest {
                system: &self.system_prompt,
                messages: turn.messages(),
                tools: &tools,
                max_tokens: self.settings.max_tokens,
            };
            let response = tokio::select! {
                response = self.provider.chat_streaming(request, &on_text) => response?,
                () = stop.cancelled() => bail!(Stopped),
            };
            observer.event(AgentEvent::Usage(response.usage));

            let mut content = response.content;
            // The Claude API rejects empty text blocks in a request.
            content.retain(|block| !matches!(block, ContentBlock::Text { text } if text.trim().is_empty()));
            for block in &content {
                if let ContentBlock::Text { text } = block {
                    observer.event(AgentEvent::Text(text.clone()));
                }
            }
            match turn.record_reply(content, response.stop_reason, self.settings.max_tokens)? {
                NextStep::RunTools(calls) => {
                    let mut results = Vec::with_capacity(calls.len());
                    for call in calls {
                        results.push(self.run_tool(conversation, call, observer, stop).await?);
                    }
                    turn.record_results(results);
                }
                NextStep::AskAgain => {}
                NextStep::Finished => return Ok(turn.finish()),
            }
        }
    }

    async fn run_tool(
        &self,
        conversation: ConversationId,
        call: ToolCall,
        observer: &dyn TurnObserver,
        stop: &CancellationToken,
    ) -> Result<ContentBlock> {
        let ToolCall { id, name, input } = call;
        let result = |content: String, is_error: bool| ContentBlock::ToolResult {
            tool_use_id: id.clone(),
            content,
            is_error,
        };
        let audit = async |outcome: AuditOutcome, detail: Option<&str>| {
            let record = ToolRecord::new(self.clock.now(), Some(conversation), &name, &input, outcome, detail);
            // A failure to write the audit log is reported but doesn't stop the turn.
            if let Err(err) = self.audit.record(&record).await {
                tracing::warn!("could not write the audit log: {err:#}");
            }
        };
        let Some(tool) = self.tools.get(&name) else {
            audit(AuditOutcome::UnknownTool, None).await;
            return Ok(result(format!("Unknown tool: {name}"), true));
        };
        if tool.needs_confirmation() && !self.approved(conversation, &name, &input, observer, stop).await? {
            audit(AuditOutcome::Declined, None).await;
            return Ok(result("The user declined this action.".into(), true));
        }
        if stop.is_cancelled() {
            bail!(Stopped);
        }
        observer.event(AgentEvent::ToolStarted {
            name: name.clone(),
            input: input.clone(),
        });
        let outcome = tool.call(input.clone()).await;
        observer.event(AgentEvent::ToolFinished {
            name: name.clone(),
            ok: outcome.is_ok(),
        });
        Ok(match outcome {
            Ok(output) => {
                audit(AuditOutcome::Ok, Some(&output)).await;
                result(output, false)
            }
            Err(err) => {
                let message = format!("{err:#}");
                audit(AuditOutcome::Error, Some(&message)).await;
                result(message, true)
            }
        })
    }

    async fn approved(
        &self,
        conversation: ConversationId,
        tool: &str,
        input: &Value,
        observer: &dyn TurnObserver,
        stop: &CancellationToken,
    ) -> Result<bool> {
        let mut waiting = self.approvals.request(conversation, tool, input);
        let approval = waiting.approval.clone();
        observer.event(AgentEvent::ApprovalRequested(approval.clone()));
        let decision = tokio::select! {
            decision = waiting.decision() => Some(decision?),
            () = stop.cancelled() => None,
        };
        drop(waiting);
        observer.event(AgentEvent::ApprovalResolved {
            approval,
            decision: decision.clone(),
        });
        match decision {
            Some(decision) => Ok(decision.approved),
            None => bail!(Stopped),
        }
    }
}

fn system_prompt(settings: &AssistantSettings) -> String {
    let name = &settings.name;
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
- You keep the user's goals, tasks, events and weekly routines in your own records \
(list_work, list_schedule and the save_* tools). Check them before answering questions \
about what is due or planned, and keep them up to date as {user} tells you things. \
Records change only when asked or clearly implied; say what you changed.
- If you don't have access to something yet, such as email, external calendars or \
Moodle, say so plainly instead of pretending.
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
