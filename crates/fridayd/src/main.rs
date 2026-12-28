//! `fridayd`: the long-running Friday process. It owns the agent and its conversations,
//! and serves clients (the `friday` CLI now; voice and a menu-bar app later) over a
//! local socket that only your user can open.

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(version, about = "The Friday daemon")]
struct Args {
    /// Config file (default: `friday config path`).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Socket to listen on.
    #[arg(long)]
    socket: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    let args = Args::parse();
    let (config, config_path) = friday_core::Config::load(args.config.as_deref())?;
    tracing::info!("config: {}", config_path.display());
    tracing::info!(
        "loading `{}` (reads its key from the OS keychain; macOS may ask you to allow that: choose Always Allow)",
        config.default_provider
    );
    let agent = friday_core::build_agent(&config)?;
    tracing::info!("provider: {} ({})", agent.provider().name(), agent.provider().model());
    let socket = match args.socket {
        Some(socket) => socket,
        None => friday_core::paths::socket_path()?,
    };
    server::run(agent, socket).await
}

#[cfg(unix)]
mod server {
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::Arc;

    use anyhow::{Context, Result, bail};
    use friday_core::async_trait;
    use friday_core::ipc::{self, ClientMessage, DaemonMessage};
    use friday_core::{Agent, AgentEvent, Session, TurnIo};
    use serde_json::Value;
    use tokio::io::BufReader;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
    use tokio::net::{UnixListener, UnixStream};
    use tokio::signal::unix::{SignalKind, signal};
    use tokio::sync::Mutex;

    struct State {
        agent: Agent,
        sessions: Mutex<HashMap<String, Arc<Mutex<Session>>>>,
    }

    impl State {
        async fn session(&self, id: &str) -> Arc<Mutex<Session>> {
            self.sessions.lock().await.entry(id.to_string()).or_default().clone()
        }
    }

    pub async fn run(agent: Agent, socket: PathBuf) -> Result<()> {
        if let Some(dir) = socket.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        }
        if socket.exists() {
            if UnixStream::connect(&socket).await.is_ok() {
                bail!("fridayd is already running at {}", socket.display());
            }
            std::fs::remove_file(&socket)?; // left over from a crash
        }
        let listener =
            UnixListener::bind(&socket).with_context(|| format!("could not listen on {}", socket.display()))?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        tracing::info!("listening on {}", socket.display());

        let state = Arc::new(State {
            agent,
            sessions: Mutex::new(HashMap::new()),
        });
        let mut terminate = signal(SignalKind::terminate())?;
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = accepted?;
                    let state = state.clone();
                    tokio::spawn(async move {
                        if let Err(err) = serve(state, stream).await {
                            tracing::warn!("client connection ended with an error: {err:#}");
                        }
                    });
                }
                _ = tokio::signal::ctrl_c() => break,
                _ = terminate.recv() => break,
            }
        }
        tracing::info!("shutting down");
        let _ = std::fs::remove_file(&socket);
        Ok(())
    }

    async fn serve(state: Arc<State>, stream: UnixStream) -> Result<()> {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        while let Some(message) = ipc::recv::<_, ClientMessage>(&mut reader).await? {
            match message {
                ClientMessage::Status => {
                    let provider = state.agent.provider();
                    let status = DaemonMessage::Status {
                        provider: provider.name().into(),
                        model: provider.model().into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                    };
                    ipc::send(&mut writer, &status).await?;
                }
                ClientMessage::Reset { session } => {
                    state.session(&session).await.lock().await.messages.clear();
                    ipc::send(&mut writer, &DaemonMessage::Ok).await?;
                }
                ClientMessage::Chat { session, text } => {
                    let session = state.session(&session).await;
                    let mut session = session.lock().await;
                    let mut io = SocketIo {
                        reader: &mut reader,
                        writer: &mut writer,
                    };
                    let reply = match state.agent.run_turn(&mut session, &text, &mut io).await {
                        Ok(text) => DaemonMessage::Done { text },
                        Err(err) => DaemonMessage::Error {
                            message: format!("{err:#}"),
                        },
                    };
                    ipc::send(&mut writer, &reply).await?;
                }
                ClientMessage::Confirm { .. } => {
                    let message = "nothing is waiting for confirmation".to_string();
                    ipc::send(&mut writer, &DaemonMessage::Error { message }).await?;
                }
            }
        }
        Ok(())
    }

    /// Streams a turn's events to the client and asks it for confirmations.
    struct SocketIo<'a> {
        reader: &'a mut BufReader<OwnedReadHalf>,
        writer: &'a mut OwnedWriteHalf,
    }

    #[async_trait]
    impl TurnIo for SocketIo<'_> {
        async fn event(&mut self, event: AgentEvent) -> Result<()> {
            let message = match event {
                AgentEvent::Text(text) => DaemonMessage::Text { text },
                AgentEvent::ToolStarted { name, input } => DaemonMessage::ToolStarted { name, input },
                AgentEvent::ToolFinished { name, ok } => DaemonMessage::ToolFinished { name, ok },
                AgentEvent::Usage(usage) => {
                    tracing::debug!(input = usage.input_tokens, output = usage.output_tokens, "usage");
                    return Ok(());
                }
            };
            ipc::send(&mut *self.writer, &message).await
        }

        async fn confirm(&mut self, tool: &str, input: &Value) -> Result<bool> {
            let request = DaemonMessage::ConfirmRequest {
                tool: tool.into(),
                input: input.clone(),
            };
            ipc::send(&mut *self.writer, &request).await?;
            loop {
                match ipc::recv::<_, ClientMessage>(&mut *self.reader).await? {
                    Some(ClientMessage::Confirm { approve }) => return Ok(approve),
                    Some(_) => {
                        let message = "answer the confirmation first".to_string();
                        ipc::send(&mut *self.writer, &DaemonMessage::Error { message }).await?;
                    }
                    None => bail!("the client disconnected while Friday was waiting for confirmation"),
                }
            }
        }
    }
}

#[cfg(not(unix))]
mod server {
    use std::path::PathBuf;

    use anyhow::{Result, bail};
    use friday_core::Agent;

    pub async fn run(_agent: Agent, _socket: PathBuf) -> Result<()> {
        bail!("fridayd runs on macOS and Linux for now; Windows support is planned for a later phase")
    }
}
