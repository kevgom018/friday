//! One MCP server's process: started when it's needed, stopped when nobody uses it.

use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use friday_application::ports::IntegrationKind;
use friday_domain::integrations::{Account, IntegrationName};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ClientCapabilities, ClientConfig, ClientJsonRpcMessage,
    ClientNotification, ContentBlock, CustomNotification, Implementation, JsonObject, ProtocolVersion,
};
use rmcp::service::{Peer, RoleClient, RunningService, ServiceError};
use rmcp::transport::{TokioChildProcess, Transport};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt};
use tokio::process::Command;
use tokio::time::{Instant, timeout};

use super::Limits;
use crate::accounts::{Accounts, CREDENTIAL, SERVE};

/// A server whose sign-in ends sooner than this gets a new one before its next call.
const TIME_TO_SPARE: Duration = Duration::from_secs(120);

/// The longest message to accept. Longer ones are thrown away as they arrive.
const LONGEST_MESSAGE: usize = 4 * 1024 * 1024;
/// How many pages of tools to read, from a server that may never stop sending more.
const MOST_PAGES: usize = 10;
/// The only variables a server gets, so it never sees a key from Friday's environment.
const PASSED_ON: &[&str] = &[
    "HOME", "LANG", "LC_ALL", "LC_CTYPE", "LOGNAME", "PATH", "SHELL", "TMPDIR", "USER",
];

/// Friday's side of the conversation. It offers servers nothing: requests to use her model or
/// to ask the user something are refused, which is what the SDK does by default.
struct Friday;

impl ClientHandler for Friday {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("friday", env!("CARGO_PKG_VERSION")),
        )
    }
}

type Running = RunningService<RoleClient, Friday>;

struct Process {
    line: Running,
    /// When what it signs in with stops working.
    expires: Option<DateTime<Utc>>,
}

impl Process {
    fn is_gone(&self) -> bool {
        self.line.is_transport_closed()
    }

    fn is_fresh(&self) -> bool {
        self.expires.is_none_or(|expires| Utc::now() + TIME_TO_SPARE < expires)
    }

    async fn stop(self) {
        // Closes its input, then insists. An error only means it's gone already.
        let _ = self.line.cancel().await;
    }
}

pub struct Server {
    pub name: IntegrationName,
    pub kind: IntegrationKind,
    accounts: Arc<Accounts>,
    limits: Limits,
    running: tokio::sync::Mutex<Option<Process>>,
    /// Calls under way, so an idle server isn't stopped in the middle of one.
    busy: AtomicUsize,
    last_used: Mutex<Instant>,
    /// Disconnected or replaced. A turn may still hold its tools; they mustn't start it again.
    retired: AtomicBool,
    /// Whether what it signed in with can read mail.
    has_mail: AtomicBool,
}

/// Counts a call for as long as it exists.
struct InUse<'a>(&'a Server);

impl<'a> InUse<'a> {
    fn begin(server: &'a Server) -> Self {
        server.busy.fetch_add(1, Ordering::SeqCst);
        Self(server)
    }
}

impl Drop for InUse<'_> {
    fn drop(&mut self) {
        *self.0.last_used.lock().unwrap_or_else(PoisonError::into_inner) = Instant::now();
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Server {
    pub fn new(name: IntegrationName, kind: IntegrationKind, accounts: Arc<Accounts>, limits: Limits) -> Self {
        Self {
            name,
            kind,
            accounts,
            limits,
            running: tokio::sync::Mutex::new(None),
            busy: AtomicUsize::new(0),
            last_used: Mutex::new(Instant::now()),
            retired: AtomicBool::new(false),
            has_mail: AtomicBool::new(false),
        }
    }

    /// Known once it has started.
    pub fn has_mail(&self) -> bool {
        self.has_mail.load(Ordering::SeqCst)
    }

    /// What it offers, in its own words.
    pub async fn tools(self: &Arc<Self>) -> Result<Vec<rmcp::model::Tool>> {
        let _in_use = InUse::begin(self);
        let peer = self.peer().await?;
        match timeout(self.limits.start, peer.list_all_tools_with_max_pages(MOST_PAGES)).await {
            Ok(listed) => Ok(listed?.items),
            Err(_) => Err(self.too_slow()),
        }
    }

    fn too_slow(&self) -> anyhow::Error {
        anyhow!(
            "it started but didn't say what it offers within {} seconds",
            self.limits.start.as_secs()
        )
    }

    pub async fn call(self: &Arc<Self>, tool: &str, input: JsonObject) -> Result<CallToolResult> {
        let _in_use = InUse::begin(self);
        let name = &self.name;
        let peer = self.peer().await;
        let peer = peer.with_context(|| format!("the `{name}` integration isn't working"))?;
        let request = CallToolRequestParams::new(tool.to_string()).with_arguments(input);
        let answer = match timeout(self.limits.call, peer.call_tool_once(request)).await {
            Ok(answer) => answer,
            Err(_) => {
                // Whatever it's stuck on, the next call gets a fresh one.
                self.stop().await;
                bail!(
                    "the `{name}` integration didn't answer within {} seconds; it may or may not have finished",
                    self.limits.call.as_secs()
                );
            }
        };
        match answer {
            Ok(CallToolResponse::Complete(result)) => Ok(result),
            Ok(_) => bail!("the `{name}` integration needs something Friday doesn't support yet"),
            Err(ServiceError::TransportClosed | ServiceError::TransportSend(_)) => {
                bail!("the `{name}` integration stopped in the middle of this; it may or may not have finished")
            }
            // Its own words, so they're handled like any other answer from it.
            Err(ServiceError::McpError(err)) => Ok(CallToolResult::error(vec![ContentBlock::text(err.message)])),
            Err(_) => bail!("the `{name}` integration sent an answer that makes no sense"),
        }
    }

    pub async fn stop(&self) {
        let running = self.running.lock().await.take();
        if let Some(process) = running {
            process.stop().await;
        }
    }

    /// Stops it for good.
    pub async fn retire(&self) {
        self.retired.store(true, Ordering::SeqCst);
        self.stop().await;
    }

    /// The line to the process, starting it if it isn't running.
    async fn peer(self: &Arc<Self>) -> Result<Peer<RoleClient>> {
        let mut running = self.running.lock().await;
        if self.retired.load(Ordering::SeqCst) {
            bail!("it was disconnected or restarted meanwhile; try again");
        }
        if let Some(process) = running.as_ref()
            && !process.is_gone()
            // Another call may be under way (this one counts too). It gets to finish.
            && (process.is_fresh() || self.busy.load(Ordering::SeqCst) > 1)
        {
            return Ok(process.line.peer().clone());
        }
        if let Some(old) = running.take() {
            old.stop().await;
        }
        // Not part of the time limit: macOS may have to ask the user.
        let credential = match &self.kind {
            IntegrationKind::Account(account) => Some(self.accounts.credential(*account).await?),
            IntegrationKind::MailApp(chosen) => Some(self.accounts.mail_app(Some(chosen)).await?),
            IntegrationKind::Program(_) => None,
        };
        if let Some(credential) = &credential {
            self.has_mail.store(credential.has_mail, Ordering::SeqCst);
        }
        let (credential, expires) = credential.map(|one| (one.value, one.expires)).unzip();
        let line = match timeout(self.limits.start, self.start(credential)).await {
            Ok(started) => started?,
            Err(_) => return Err(self.too_slow()),
        };
        let peer = line.peer().clone();
        *running = Some(Process {
            line,
            expires: expires.flatten(),
        });
        self.stop_when_idle();
        Ok(peer)
    }

    /// How to start one of Friday's own servers.
    fn own(&self, account: Account) -> Result<(String, Vec<String>)> {
        let program = self.accounts.program()?.to_string_lossy().into_owned();
        Ok((program, vec![SERVE.into(), account.to_string()]))
    }

    async fn start(&self, credential: Option<serde_json::Value>) -> Result<Running> {
        let (program, args) = match &self.kind {
            IntegrationKind::Program(settings) => (settings.command.clone(), settings.args.clone()),
            IntegrationKind::Account(account) => self.own(*account)?,
            IntegrationKind::MailApp(_) => self.own(Account::Mail)?,
        };
        let mut command = Command::new(&program);
        command
            .args(&args)
            .env_clear()
            .envs(
                PASSED_ON
                    .iter()
                    .filter_map(|name| Some((name, std::env::var_os(name)?))),
            )
            .current_dir(std::env::temp_dir());
        let (mut process, _) = TokioChildProcess::builder(command)
            // Its own log may quote what it reads, so it isn't added to Friday's.
            .stderr(Stdio::null())
            .max_line_length(LONGEST_MESSAGE)
            .spawn()
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => {
                    anyhow!("there is no program `{program}`; check `command` in friday.toml (a full path is safest)")
                }
                _ => anyhow!(err).context(format!("could not start `{program}`")),
            })?;
        if let Some(credential) = credential {
            let first = CustomNotification::new(CREDENTIAL, Some(credential));
            let first = ClientJsonRpcMessage::notification(ClientNotification::CustomNotification(first));
            let sent = process.send(first).await;
            sent.map_err(|_| anyhow!("`{program}` stopped as soon as it started"))?;
        }
        let lifecycle = ClientLifecycleMode::Auto {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            legacy_version: Some(ProtocolVersion::V_2025_11_25),
        };
        // The SDK's errors can quote what the server sent, so they stay out of the message.
        Friday.serve_with_lifecycle(process, lifecycle).await.map_err(|_| {
            anyhow!("`{program}` started, but it isn't answering as an MCP server; run it in a terminal to see why")
        })
    }

    /// Watches the process that was just started, until it stops.
    fn stop_when_idle(self: &Arc<Self>) {
        let server = Arc::downgrade(self);
        let idle = self.limits.idle;
        tokio::spawn(async move {
            let mut wait = idle;
            loop {
                tokio::time::sleep(wait).await;
                let Some(server) = server.upgrade() else { return };
                let mut running = server.running.lock().await;
                if running.as_ref().is_none_or(Process::is_gone) {
                    return;
                }
                let unused = server
                    .last_used
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .elapsed();
                if server.busy.load(Ordering::SeqCst) > 0 {
                    wait = idle;
                } else if unused < idle {
                    wait = idle - unused;
                } else {
                    let process = running.take();
                    drop(running);
                    if let Some(process) = process {
                        process.stop().await;
                    }
                    return;
                }
            }
        });
    }

    #[cfg(test)]
    pub async fn is_running(&self) -> bool {
        let running = self.running.lock().await;
        running.as_ref().is_some_and(|process| !process.is_gone())
    }
}
