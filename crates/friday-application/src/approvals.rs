//! Use cases for approvals: a turn asks and waits, and any client answers.
//!
//! Pending approvals live in memory. If the daemon stops, their turns stop too and nothing
//! was saved, so there is nothing to restore.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Result, bail};
use friday_domain::ClientSource;
use friday_domain::approvals::{Approval, ApprovalId, Decision};
use friday_domain::conversations::ConversationId;
use serde_json::Value;
use tokio::sync::{Notify, oneshot};

use crate::ports::Clock;

struct Pending {
    approval: Approval,
    /// Wakes the waiting turn. A oneshot channel carries exactly one value.
    answer: oneshot::Sender<Decision>,
}

pub struct ApprovalService {
    pending: Mutex<HashMap<ApprovalId, Pending>>,
    clock: Arc<dyn Clock>,
    asked: Notify,
}

/// A request being waited on. Dropping it (the turn was stopped) withdraws the request.
pub struct Waiting<'a> {
    pub approval: Approval,
    answer: oneshot::Receiver<Decision>,
    service: &'a ApprovalService,
}

impl Waiting<'_> {
    pub async fn decision(&mut self) -> Result<Decision> {
        match (&mut self.answer).await {
            Ok(decision) => Ok(decision),
            Err(_) => bail!("the approval was withdrawn"),
        }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.service.lock().remove(&self.approval.id);
    }
}

impl ApprovalService {
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            clock,
            asked: Notify::new(),
        }
    }

    /// Returns when there's another request, also if it came since the last time.
    pub async fn asked(&self) {
        self.asked.notified().await;
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<ApprovalId, Pending>> {
        self.pending.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn request(&self, conversation: ConversationId, tool: &str, input: &Value, reason: &str) -> Waiting<'_> {
        let approval = Approval::request(conversation, tool, input, reason, self.clock.now());
        let (sender, receiver) = oneshot::channel();
        self.lock().insert(
            approval.id,
            Pending {
                approval: approval.clone(),
                answer: sender,
            },
        );
        self.asked.notify_one();
        Waiting {
            approval,
            answer: receiver,
            service: self,
        }
    }

    /// Oldest first.
    pub fn list(&self) -> Vec<Approval> {
        let mut approvals: Vec<_> = self.lock().values().map(|pending| pending.approval.clone()).collect();
        approvals.sort_by_key(|approval| (approval.requested_at, approval.id));
        approvals
    }

    /// Answers by full id or unique prefix. Only the first answer counts.
    pub fn answer(&self, given: &str, approved: bool, by: ClientSource) -> Result<Approval> {
        let prefix = crate::prefix("approval", given)?;
        let mut pending = self.lock();
        let matches: Vec<_> = pending
            .keys()
            .filter(|id| id.to_string().starts_with(&prefix))
            .copied()
            .take(2)
            .collect();
        let id = match matches[..] {
            [id] => id,
            [] => bail!("no approval `{given}` is waiting; it may already be answered"),
            _ => bail!("`{given}` matches more than one approval; give more of the id"),
        };
        let Some(mut found) = pending.remove(&id) else {
            bail!("no approval `{given}` is waiting");
        };
        let decision = Decision { approved, by };
        found.approval.answer(decision.clone())?;
        if found.answer.send(decision).is_err() {
            bail!("the turn that asked for this has stopped");
        }
        Ok(found.approval)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::SystemClock;

    #[tokio::test]
    async fn one_answer_reaches_the_turn_and_a_second_is_refused() {
        let service = ApprovalService::new(Arc::new(SystemClock));
        let mut waiting = service.request(ConversationId::new(), "save_note", &Value::Null, "It writes a file.");
        let id = waiting.approval.id.to_string();
        assert_eq!(service.list().len(), 1);
        service.answer(&id[..8], true, ClientSource::new("app")).unwrap();
        assert!(service.answer(&id, false, ClientSource::new("cli")).is_err());
        let decision = waiting.decision().await.unwrap();
        assert!(decision.approved);
        assert_eq!(decision.by.as_str(), "app");
    }

    #[test]
    fn a_stopped_turn_withdraws_its_request() {
        let service = ApprovalService::new(Arc::new(SystemClock));
        let waiting = service.request(ConversationId::new(), "save_note", &Value::Null, "It writes a file.");
        let id = waiting.approval.id.to_string();
        drop(waiting);
        assert!(service.list().is_empty());
        assert!(service.answer(&id, true, ClientSource::new("app")).is_err());
    }
}
