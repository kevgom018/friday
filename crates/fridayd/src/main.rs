//! `fridayd`: the long-running Friday process. It owns the agent and the database, and
//! serves clients (the `friday` CLI now; the desktop app and voice later) over a local
//! socket that only your user can open. Protocol: docs/ipc-protocol.md.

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
    let database = friday_core::paths::database_file()?;
    let store = friday_core::open_store()?;
    tracing::info!("database: {}", database.display());
    let agent = friday_core::build_agent(&config, store.clone())?;
    tracing::info!("provider: {} ({})", agent.provider().name(), agent.provider().model());
    let socket = match args.socket {
        Some(socket) => socket,
        None => friday_core::paths::socket_path()?,
    };
    server::run(agent, store, socket).await
}

#[cfg(unix)]
mod server {
    use std::collections::HashMap;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::Arc;

    use anyhow::{Context, Result, bail};
    use friday_core::async_trait;
    use friday_core::ipc::{self, ClientMessage, DaemonMessage, Event, PROTOCOL_VERSION};
    use friday_core::store::{ConversationQuery, transcript};
    use friday_core::{Agent, AgentEvent, Session, Store, TurnIo};
    use serde_json::Value;
    use tokio::io::BufReader;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
    use tokio::net::{UnixListener, UnixStream};
    use tokio::signal::unix::{SignalKind, signal};
    use tokio::sync::{Mutex, broadcast};

    /// How many events a slow subscriber may fall behind before it gets `lagged`.
    const EVENT_BUFFER: usize = 256;

    struct State {
        agent: Agent,
        store: Arc<Store>,
        /// One lock per conversation, so two clients can't run turns in it at once.
        turn_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
        events: broadcast::Sender<Event>,
    }

    impl State {
        async fn turn_lock(&self, conversation: &str) -> Arc<Mutex<()>> {
            self.turn_locks
                .lock()
                .await
                .entry(conversation.to_string())
                .or_default()
                .clone()
        }

        fn publish(&self, event: Event) {
            // An error only means nobody is subscribed.
            let _ = self.events.send(event);
        }

        fn publish_conversation(&self, conversation: &str) {
            match self.store.conversation(conversation) {
                Ok(Some(summary)) => self.publish(Event::ConversationUpdated { conversation: summary }),
                Ok(None) => {}
                Err(err) => tracing::warn!("could not read conversation {conversation}: {err:#}"),
            }
        }
    }

    pub async fn run(agent: Agent, store: Arc<Store>, socket: PathBuf) -> Result<()> {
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
            store,
            turn_locks: Mutex::new(HashMap::new()),
            events: broadcast::channel(EVENT_BUFFER).0,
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
                ClientMessage::Chat {
                    conversation,
                    text,
                    source,
                } => chat(&state, &mut reader, &mut writer, conversation, text, source).await?,
                ClientMessage::Subscribe => {
                    ipc::send(&mut writer, &DaemonMessage::Ok).await?;
                    return subscribed(&state, &mut reader, &mut writer).await;
                }
                ClientMessage::Confirm { .. } => {
                    let message = "nothing is waiting for confirmation".to_string();
                    ipc::send(&mut writer, &DaemonMessage::Error { message }).await?;
                }
                request => {
                    let reply = answer(&state, request).unwrap_or_else(|err| DaemonMessage::Error {
                        message: format!("{err:#}"),
                    });
                    ipc::send(&mut writer, &reply).await?;
                }
            }
        }
        Ok(())
    }

    /// Requests that get exactly one reply.
    fn answer(state: &State, request: ClientMessage) -> Result<DaemonMessage> {
        let store = &state.store;
        Ok(match request {
            ClientMessage::Status => {
                let provider = state.agent.provider();
                DaemonMessage::Status {
                    provider: provider.name().into(),
                    model: provider.model().into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                    protocol: PROTOCOL_VERSION,
                }
            }
            ClientMessage::ListConversations {
                limit,
                search,
                include_archived,
            } => {
                let query = ConversationQuery {
                    limit: limit.unwrap_or(50).min(500),
                    search,
                    include_archived,
                    source: None,
                };
                DaemonMessage::Conversations {
                    items: store.list_conversations(&query)?,
                }
            }
            ClientMessage::GetConversation { conversation } => {
                let id = store.resolve_conversation(&conversation)?;
                let summary = store.conversation(&id)?.context("the conversation disappeared")?;
                DaemonMessage::Conversation {
                    summary,
                    transcript: transcript(&store.messages(&id)?),
                }
            }
            ClientMessage::RenameConversation { conversation, title } => {
                let id = store.resolve_conversation(&conversation)?;
                store.rename_conversation(&id, &title)?;
                state.publish_conversation(&id);
                DaemonMessage::Ok
            }
            ClientMessage::ArchiveConversation { conversation, archived } => {
                let id = store.resolve_conversation(&conversation)?;
                store.set_archived(&id, archived)?;
                state.publish_conversation(&id);
                DaemonMessage::Ok
            }
            ClientMessage::Chat { .. } | ClientMessage::Confirm { .. } | ClientMessage::Subscribe => {
                unreachable!("handled in serve")
            }
        })
    }

    async fn chat(
        state: &State,
        reader: &mut BufReader<OwnedReadHalf>,
        writer: &mut OwnedWriteHalf,
        conversation: Option<String>,
        text: String,
        source: String,
    ) -> Result<()> {
        let opened = match conversation {
            Some(conversation) => state.store.resolve_conversation(&conversation),
            None => state.store.create_conversation(&source).map(|summary| {
                let id = summary.id.clone();
                state.publish(Event::ConversationUpdated { conversation: summary });
                id
            }),
        };
        let id = match opened {
            Ok(id) => id,
            Err(err) => {
                let message = format!("{err:#}");
                return ipc::send(writer, &DaemonMessage::Error { message }).await;
            }
        };
        ipc::send(
            writer,
            &DaemonMessage::TurnStarted {
                conversation: id.clone(),
            },
        )
        .await?;
        state.publish(Event::TurnStarted {
            conversation: id.clone(),
            text: text.clone(),
            source,
        });

        let lock = state.turn_lock(&id).await;
        let _turn = lock.lock().await;
        let mut io = SocketIo {
            reader,
            writer,
            state,
            conversation: &id,
        };
        // Reload every turn: another process (an in-process `friday`) may have added to it.
        let result = match Session::resume(&state.store, &id) {
            Ok(mut session) => state.agent.run_turn(&mut session, &text, &mut io).await,
            Err(err) => Err(err),
        };
        let (reply, error) = match result {
            Ok(text) => (DaemonMessage::Done { text }, None),
            Err(err) => {
                let message = format!("{err:#}");
                (
                    DaemonMessage::Error {
                        message: message.clone(),
                    },
                    Some(message),
                )
            }
        };
        state.publish(Event::TurnFinished {
            conversation: id.clone(),
            ok: error.is_none(),
            error,
        });
        state.publish_conversation(&id);
        ipc::send(writer, &reply).await
    }

    /// Streams every event to a subscriber until it disconnects.
    async fn subscribed(
        state: &State,
        reader: &mut BufReader<OwnedReadHalf>,
        writer: &mut OwnedWriteHalf,
    ) -> Result<()> {
        let mut events = state.events.subscribe();
        loop {
            tokio::select! {
                event = events.recv() => {
                    let event = match event {
                        Ok(event) => event,
                        Err(broadcast::error::RecvError::Lagged(missed)) => Event::Lagged { missed },
                        Err(broadcast::error::RecvError::Closed) => return Ok(()),
                    };
                    ipc::send(writer, &DaemonMessage::Event { event }).await?;
                }
                message = ipc::recv::<_, ClientMessage>(reader) => match message {
                    Ok(Some(_)) => {
                        let message = "this connection is subscribed to events; open another for requests".to_string();
                        ipc::send(writer, &DaemonMessage::Error { message }).await?;
                    }
                    Ok(None) | Err(_) => return Ok(()),
                },
            }
        }
    }

    /// Streams a turn's events to the client that started it, publishes them to
    /// subscribers, and asks that client for confirmations.
    struct SocketIo<'a> {
        reader: &'a mut BufReader<OwnedReadHalf>,
        writer: &'a mut OwnedWriteHalf,
        state: &'a State,
        conversation: &'a str,
    }

    #[async_trait]
    impl TurnIo for SocketIo<'_> {
        async fn event(&mut self, event: AgentEvent) -> Result<()> {
            let conversation = self.conversation.to_string();
            let (message, event) = match event {
                AgentEvent::Text(text) => (
                    DaemonMessage::Text { text: text.clone() },
                    Event::Text { conversation, text },
                ),
                AgentEvent::ToolStarted { name, input } => (
                    DaemonMessage::ToolStarted {
                        name: name.clone(),
                        input: input.clone(),
                    },
                    Event::ToolStarted {
                        conversation,
                        name,
                        input,
                    },
                ),
                AgentEvent::ToolFinished { name, ok } => (
                    DaemonMessage::ToolFinished { name: name.clone(), ok },
                    Event::ToolFinished { conversation, name, ok },
                ),
                AgentEvent::Usage(usage) => {
                    tracing::debug!(input = usage.input_tokens, output = usage.output_tokens, "usage");
                    return Ok(());
                }
            };
            self.state.publish(event);
            ipc::send(&mut *self.writer, &message).await
        }

        async fn confirm(&mut self, tool: &str, input: &Value) -> Result<bool> {
            self.state.publish(Event::ConfirmRequested {
                conversation: self.conversation.to_string(),
                tool: tool.into(),
                input: input.clone(),
            });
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

    use std::sync::Arc;

    use anyhow::{Result, bail};
    use friday_core::{Agent, Store};

    pub async fn run(_agent: Agent, _store: Arc<Store>, _socket: PathBuf) -> Result<()> {
        bail!("fridayd runs on macOS and Linux for now; Windows support is planned for a later phase")
    }
}
