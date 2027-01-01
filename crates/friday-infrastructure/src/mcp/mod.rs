//! The MCP client (docs/decisions/0009-integrations-as-mcp-servers.md). Each integration is a
//! program of its own that Friday talks to over its standard input and output.
//!
//! Nothing a server does may hurt Friday: every exchange has a time limit, what it sends has
//! a size limit, and if it crashes the next use starts it again. What it says is untrusted:
//! its words are marked as data for the model, and its claim that a tool only reads counts
//! only if the user trusts that server.

mod server;
mod tool;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use friday_application::ports::{IntegrationHost, IntegrationKind, Opened};
use friday_domain::integrations::{Account, FoundMailAccount, IntegrationName};

use crate::accounts::Accounts;
use crate::accounts::mac_mail::PATIENCE_FOR_THE_USER;
use server::Server;

/// How long to wait for a server, and how long to keep one that nobody uses.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// To start and say what it offers. `npx` may have to download the server first.
    pub start: Duration,
    /// For one tool call.
    pub call: Duration,
    /// Without use before it's stopped, so that Friday stays light (NFR-1).
    pub idle: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(30),
            call: Duration::from_secs(60),
            idle: Duration::from_secs(300),
        }
    }
}

pub struct McpHost {
    servers: Mutex<HashMap<IntegrationName, Arc<Server>>>,
    accounts: Arc<Accounts>,
    limits: Limits,
}

impl McpHost {
    pub fn new(accounts: Accounts, limits: Limits) -> Self {
        Self {
            servers: Mutex::default(),
            accounts: Arc::new(accounts),
            limits,
        }
    }

    fn servers(&self) -> MutexGuard<'_, HashMap<IntegrationName, Arc<Server>>> {
        self.servers.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait]
impl IntegrationHost for McpHost {
    async fn open(&self, name: &IntegrationName, kind: &IntegrationKind) -> Result<Opened> {
        // Always a new process: refreshing should also help with one that's stuck. The old one
        // isn't retired until the new one works, so its tools can still start it again.
        let old = self.servers().get(name).cloned();
        if let Some(old) = &old {
            old.stop().await;
        }
        let server = Arc::new(Server::new(
            name.clone(),
            kind.clone(),
            self.accounts.clone(),
            self.limits,
        ));
        let offered = match server.tools().await {
            Ok(offered) => offered,
            Err(err) => {
                server.stop().await;
                return Err(err);
            }
        };
        let opened = Opened {
            tools: tool::accepted(&server, offered),
            items: match kind {
                IntegrationKind::Account(_) | IntegrationKind::MailApp(_) => {
                    Some(Arc::new(tool::Importer(server.clone())))
                }
                IntegrationKind::Program(_) => None,
            },
            mailbox: match kind {
                IntegrationKind::Account(_) | IntegrationKind::MailApp(_) if server.has_mail() => {
                    Some(Arc::new(tool::AccountMail(server.clone())))
                }
                _ => None,
            },
        };
        self.servers().insert(name.clone(), server);
        if let Some(old) = old {
            old.retire().await;
        }
        Ok(opened)
    }

    async fn close(&self, name: &IntegrationName) {
        let server = self.servers().remove(name);
        if let Some(server) = server {
            server.retire().await;
        }
    }

    async fn sign_out(&self, account: Account) -> Result<()> {
        self.accounts.sign_out(account).await
    }

    async fn offers(&self, account: Account) -> bool {
        self.accounts.offers(account).await
    }

    async fn mail_accounts(&self) -> Result<Vec<FoundMailAccount>> {
        // Apart from the one that may be reading the chosen account, and only for this.
        let limits = Limits {
            call: PATIENCE_FOR_THE_USER + Duration::from_secs(10),
            ..self.limits
        };
        let kind = IntegrationKind::Account(Account::Mail);
        let server = Arc::new(Server::new(
            Account::Mail.integration(),
            kind,
            self.accounts.clone(),
            limits,
        ));
        let found = tool::mail_accounts(&server).await;
        server.retire().await;
        found
    }
}

#[cfg(all(test, unix))]
mod tests;
