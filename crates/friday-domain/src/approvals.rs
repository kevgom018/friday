//! **Approvals**: Friday asking before she acts outside her own records
//! (docs/decisions/0006-confirm-external-side-effects.md).

use anyhow::{Result, bail};
use serde_json::Value;

use crate::conversations::ConversationId;
use crate::shared::{ClientSource, Timestamp, typed_id};

typed_id!(ApprovalId);

/// Whether a tool may run now. Each tool decides this from its input, before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permission {
    Allowed,
    /// Only if the user says yes. The reason is shown to them.
    Ask(String),
    /// Never, whatever the user says. The model gets the reason.
    Refused(String),
}

/// The user's answer, and the client it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub approved: bool,
    pub by: ClientSource,
}

/// A tool waiting for a yes or no. It's answered once: the first answer wins.
#[derive(Debug, Clone, PartialEq)]
pub struct Approval {
    pub id: ApprovalId,
    pub conversation: ConversationId,
    pub tool: String,
    pub input: Value,
    /// Why Friday has to ask.
    pub reason: String,
    pub requested_at: Timestamp,
    decision: Option<Decision>,
}

impl Approval {
    pub fn request(conversation: ConversationId, tool: &str, input: &Value, reason: &str, now: Timestamp) -> Self {
        Self {
            id: ApprovalId::new(),
            conversation,
            tool: tool.to_string(),
            input: input.clone(),
            reason: reason.to_string(),
            requested_at: now,
            decision: None,
        }
    }

    pub fn answer(&mut self, decision: Decision) -> Result<()> {
        if let Some(earlier) = &self.decision {
            bail!("this was already answered from `{}`", earlier.by);
        }
        self.decision = Some(decision);
        Ok(())
    }

    pub fn decision(&self) -> Option<&Decision> {
        self.decision.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_answer_wins() {
        let now = Timestamp::parse("2027-01-01T00:00:00Z").unwrap();
        let mut approval = Approval::request(
            ConversationId::new(),
            "save_note",
            &Value::Null,
            "It writes a file.",
            now,
        );
        let answer = |approved, by: &str| Decision {
            approved,
            by: ClientSource::new(by),
        };
        approval.answer(answer(true, "app")).unwrap();
        assert!(approval.answer(answer(false, "cli")).is_err());
        assert_eq!(approval.decision(), Some(&answer(true, "app")));
    }
}
