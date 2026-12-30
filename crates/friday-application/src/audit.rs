//! Use cases for the audit log: reading it. Only the agent writes to it.

use std::sync::Arc;

use anyhow::Result;
use friday_domain::audit::{AuditEntry, AuditLog, AuditQuery};

const MAX_LIMIT: u32 = 500;

pub struct AuditService {
    log: Arc<dyn AuditLog>,
}

impl AuditService {
    pub fn new(log: Arc<dyn AuditLog>) -> Self {
        Self { log }
    }

    pub async fn list(&self, mut query: AuditQuery) -> Result<Vec<AuditEntry>> {
        query.limit = query.limit.clamp(1, MAX_LIMIT);
        self.log.list(&query).await
    }
}
