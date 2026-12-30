//! The **assistant**: one turn, from what the user said to Friday's final answer, with the
//! rules about what may enter a conversation's history.

use anyhow::{Result, bail};
use serde_json::Value;

use crate::messages::{ContentBlock, Message};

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

/// A tool the model asked to run.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
}

/// What to do after a reply from the model.
#[derive(Debug, Clone, PartialEq)]
pub enum NextStep {
    /// Run these, then give all their results to [`Turn::record_results`].
    RunTools(Vec<ToolCall>),
    AskAgain,
    Finished,
}

/// One user request being worked on. Its messages reach the conversation only if it
/// finishes, so a failed turn leaves no trace.
#[derive(Debug, Clone)]
pub struct Turn {
    /// The earlier messages the model sees, then this turn's.
    messages: Vec<Message>,
    first: usize,
    said: Vec<String>,
    steps_left: usize,
    max_steps: usize,
}

/// What a finished turn adds to the conversation.
#[derive(Debug, Clone, PartialEq)]
pub struct FinishedTurn {
    pub messages: Vec<Message>,
    /// Everything Friday said, joined with newlines.
    pub text: String,
}

impl Turn {
    /// `context` is what the model already sees; `runtime` is the block with the local time.
    pub fn begin(context: Vec<Message>, runtime: String, user_text: &str, max_steps: usize) -> Self {
        let first = context.len();
        let mut messages = context;
        messages.push(Message::user(vec![
            ContentBlock::Text { text: runtime },
            ContentBlock::Text {
                text: user_text.to_string(),
            },
        ]));
        Self {
            messages,
            first,
            said: Vec::new(),
            steps_left: max_steps,
            max_steps,
        }
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Counts one call to the model, refusing once the limit is reached.
    pub fn take_step(&mut self) -> Result<()> {
        if self.steps_left == 0 {
            bail!("no final answer after {} steps", self.max_steps);
        }
        self.steps_left -= 1;
        Ok(())
    }

    /// Adds the model's reply. A refusal, or a reply cut off mid tool call, must never go
    /// into the history, so those end the turn with an error.
    pub fn record_reply(&mut self, content: Vec<ContentBlock>, stop: StopReason, max_tokens: u32) -> Result<NextStep> {
        for block in &content {
            if let ContentBlock::Text { text } = block {
                self.said.push(text.clone());
            }
        }
        Ok(match stop {
            StopReason::ToolUse => {
                let calls = content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolUse { id, name, input } => Some(ToolCall {
                            id: id.clone(),
                            name: name.clone(),
                            input: input.clone(),
                        }),
                        _ => None,
                    })
                    .collect();
                self.messages.push(Message::assistant(content));
                NextStep::RunTools(calls)
            }
            StopReason::PauseTurn => {
                self.messages.push(Message::assistant(content));
                NextStep::AskAgain
            }
            StopReason::EndTurn | StopReason::Other(_) => {
                if !content.is_empty() {
                    self.messages.push(Message::assistant(content));
                }
                NextStep::Finished
            }
            StopReason::MaxTokens => bail!("the reply was cut off at max_tokens ({max_tokens})"),
            StopReason::Refusal => bail!("the model declined this request"),
        })
    }

    /// Every call needs a result, and all results go back in one message.
    pub fn record_results(&mut self, results: Vec<ContentBlock>) {
        self.messages.push(Message::user(results));
    }

    pub fn finish(mut self) -> FinishedTurn {
        FinishedTurn {
            messages: self.messages.split_off(self.first),
            text: self.said.join("\n"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(steps: usize) -> Turn {
        let earlier = vec![Message::user(vec![]), Message::assistant(vec![])];
        Turn::begin(earlier, "<context>now</context>".into(), "hi", steps)
    }

    fn text(text: &str) -> Vec<ContentBlock> {
        vec![ContentBlock::Text { text: text.into() }]
    }

    #[test]
    fn a_finished_turn_holds_only_its_own_messages() {
        let mut turn = turn(3);
        assert_eq!(turn.messages().len(), 3);
        let next = turn.record_reply(text("Hello"), StopReason::EndTurn, 10).unwrap();
        assert_eq!(next, NextStep::Finished);
        let finished = turn.finish();
        assert_eq!(finished.messages.len(), 2);
        assert_eq!(finished.text, "Hello");
    }

    #[test]
    fn refusals_and_cut_off_replies_never_enter_the_history() {
        for stop in [StopReason::Refusal, StopReason::MaxTokens] {
            let mut turn = turn(3);
            assert!(turn.record_reply(text("no"), stop, 10).is_err());
            assert_eq!(turn.messages().len(), 3);
        }
    }

    #[test]
    fn steps_run_out() {
        let mut turn = turn(1);
        turn.take_step().unwrap();
        assert!(turn.take_step().unwrap_err().to_string().contains("after 1 steps"));
    }
}
