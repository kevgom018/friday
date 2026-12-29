//! `friday`: talk to Friday from a terminal.
//!
//! It connects to `fridayd` when the daemon is running. Otherwise it runs the agent
//! in this process, which is handy while developing.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use friday_core::store::{ConversationQuery, TranscriptItem, transcript};
use friday_core::{Agent, AgentEvent, Config, Session, Store, TurnIo, async_trait};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader, Lines, Stdin};

#[derive(Parser)]
#[command(name = "friday", version, about = "Talk to Friday")]
struct Cli {
    /// Config file (default: see `friday config path`).
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// The daemon's socket.
    #[arg(long, global = true)]
    socket: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Chat with Friday (the default). Starts a new conversation unless told otherwise.
    Chat {
        /// Run the agent in this process instead of connecting to fridayd.
        #[arg(long)]
        local: bool,
        /// Continue the most recent conversation.
        #[arg(long, short, conflicts_with = "conversation")]
        resume: bool,
        /// Continue this conversation (an id, or the start of one, from `friday history`).
        #[arg(long, short)]
        conversation: Option<String>,
    },
    /// Ask one question and exit.
    Ask {
        question: Vec<String>,
        #[arg(long)]
        local: bool,
    },
    /// List saved conversations, newest first.
    History {
        /// Only conversations whose title or messages contain this text.
        search: Option<String>,
        /// How many to show.
        #[arg(long, short = 'n', default_value_t = 20)]
        limit: u32,
        /// Include archived conversations.
        #[arg(long)]
        all: bool,
    },
    /// Print a saved conversation.
    Show {
        /// An id, or the start of one, from `friday history`.
        conversation: String,
    },
    /// Show whether fridayd is running and which model it uses.
    Status,
    /// Save or remove API keys in the OS keychain.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// Find or create the config file.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Subcommand)]
enum AuthCommand {
    /// Save a key for a provider in friday.toml, such as `claude` or `vllm`.
    Set { provider: String },
    /// Remove a provider's saved key.
    Remove { provider: String },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Print where Friday reads its config.
    Path,
    /// Write the example config there, unless a config already exists.
    Init,
}

const EXAMPLE_CONFIG: &str = include_str!("../../../friday.example.toml");

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "warn".into()))
        .with_writer(std::io::stderr)
        .init();
    let cli = Cli::parse();
    let socket = match &cli.socket {
        Some(socket) => socket.clone(),
        None => friday_core::paths::socket_path()?,
    };
    let mut input = Input::new();

    match cli.command.unwrap_or(Command::Chat {
        local: false,
        resume: false,
        conversation: None,
    }) {
        Command::Chat {
            local,
            resume,
            conversation,
        } => {
            let store = friday_core::open_store()?;
            let conversation = match (conversation, resume) {
                (Some(conversation), _) => Some(store.resolve_conversation(&conversation)?),
                (None, true) => match store.latest_conversation(None)? {
                    Some(latest) => Some(latest.id),
                    None => bail!("there is no conversation to resume yet"),
                },
                (None, false) => None,
            };
            if let Some(id) = &conversation {
                print_transcript(&store, id, Some(6))?;
            }
            let mut backend = connect(local, &socket, cli.config.as_deref(), store, conversation).await?;
            println!("{} Type a message; /new starts over, /quit exits.", backend.describe());
            loop {
                prompt("you> ");
                let Some(line) = input.line().await? else { break };
                match line.trim() {
                    "" => continue,
                    "/quit" | "/exit" => break,
                    "/new" => {
                        backend.start_new();
                        println!("Started a new conversation.");
                    }
                    text => {
                        if let Err(err) = backend.turn(text, &mut input).await {
                            eprintln!("error: {err:#}");
                        }
                    }
                }
            }
        }
        Command::Ask { question, local } => {
            let question = question.join(" ");
            if question.trim().is_empty() {
                bail!("usage: friday ask <question>");
            }
            let store = friday_core::open_store()?;
            let mut backend = connect(local, &socket, cli.config.as_deref(), store, None).await?;
            backend.turn(&question, &mut input).await?;
        }
        Command::History { search, limit, all } => {
            let store = friday_core::open_store()?;
            let query = ConversationQuery {
                limit,
                search,
                include_archived: all,
                source: None,
            };
            let conversations = store.list_conversations(&query)?;
            if conversations.is_empty() {
                println!("No conversations yet.");
            }
            for conversation in conversations {
                let title = conversation.title.as_deref().unwrap_or("(untitled)");
                let archived = if conversation.archived { " [archived]" } else { "" };
                println!(
                    "{}  {}  {:>4} msgs  {title}{archived}",
                    &conversation.id[..8],
                    dim(&local_time(&conversation.updated_at)),
                    conversation.message_count,
                );
            }
        }
        Command::Show { conversation } => {
            let store = friday_core::open_store()?;
            let id = store.resolve_conversation(&conversation)?;
            print_transcript(&store, &id, None)?;
        }
        Command::Status => match DaemonBackend::connect(&socket, None).await {
            Ok(mut daemon) => println!("{}", daemon.status().await?),
            Err(_) => println!("fridayd is not running (socket: {})", socket.display()),
        },
        Command::Auth { command } => match command {
            AuthCommand::Set { provider } => {
                let key = rpassword::prompt_password(format!("Key for `{provider}` (input hidden): "))?;
                let key = key.trim();
                if key.is_empty() {
                    bail!("no key entered");
                }
                friday_core::secrets::set(&provider, key)?;
                println!("Saved in the OS keychain. Restart fridayd if it is running.");
            }
            AuthCommand::Remove { provider } => {
                if friday_core::secrets::delete(&provider)? {
                    println!("Removed.");
                } else {
                    println!("No key was saved for `{provider}`.");
                }
            }
        },
        Command::Config { command } => {
            let (_, path) = Config::load(cli.config.as_deref())?;
            match command {
                ConfigCommand::Path => println!("{}", path.display()),
                ConfigCommand::Init => {
                    if path.exists() {
                        println!("A config already exists at {}", path.display());
                    } else {
                        if let Some(dir) = path.parent() {
                            std::fs::create_dir_all(dir)?;
                        }
                        std::fs::write(&path, EXAMPLE_CONFIG)?;
                        println!("Wrote {}", path.display());
                    }
                }
            }
        }
    }
    Ok(())
}

/// An RFC 3339 UTC time as local `YYYY-MM-DD HH:MM`.
fn local_time(utc: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(utc)
        .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| utc.to_string())
}

/// Prints a conversation, or only its last `tail` lines.
fn print_transcript(store: &Store, id: &str, tail: Option<usize>) -> Result<()> {
    let Some(summary) = store.conversation(id)? else {
        bail!("no conversation `{id}`");
    };
    let items = transcript(&store.messages(id)?);
    let title = summary.title.as_deref().unwrap_or("(untitled)");
    println!(
        "{}",
        dim(&format!(
            "── {title} ({}, {})",
            &id[..8],
            local_time(&summary.created_at)
        ))
    );
    let skip = tail.map_or(0, |tail| items.len().saturating_sub(tail));
    if skip > 0 {
        println!("{}", dim(&format!("  … {skip} earlier lines")));
    }
    for item in &items[skip..] {
        match item {
            TranscriptItem::User { text, .. } => println!("you> {text}"),
            TranscriptItem::Assistant { text, .. } => println!("friday> {text}"),
            TranscriptItem::ToolCall { tool, .. } => println!("{}", dim(&format!("  · {tool}"))),
            TranscriptItem::ToolResult {
                is_error: true, output, ..
            } => {
                println!("{}", dim(&format!("  · failed: {output}")))
            }
            TranscriptItem::ToolResult { .. } => {}
        }
    }
    Ok(())
}

fn prompt(text: &str) {
    print!("{text}");
    let _ = std::io::stdout().flush();
}

fn dim(text: &str) -> String {
    if std::io::stdout().is_terminal() {
        format!("\x1b[2m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// Lines from stdin, shared by the chat prompt and confirmation questions.
struct Input {
    lines: Lines<BufReader<Stdin>>,
}

impl Input {
    fn new() -> Self {
        Self {
            lines: BufReader::new(tokio::io::stdin()).lines(),
        }
    }

    async fn line(&mut self) -> Result<Option<String>> {
        Ok(self.lines.next_line().await?)
    }

    async fn confirm(&mut self, tool: &str, input: &Value) -> Result<bool> {
        println!("Friday wants to run `{tool}` with {input}");
        prompt("Allow? [y/N] ");
        let answer = self.line().await?.unwrap_or_default();
        Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
    }
}

fn show(event: &AgentEvent) {
    match event {
        AgentEvent::Text(text) => println!("friday> {text}"),
        AgentEvent::ToolStarted { name, .. } => println!("{}", dim(&format!("  · {name}…"))),
        AgentEvent::ToolFinished { name, ok: false } => println!("{}", dim(&format!("  · {name} failed"))),
        AgentEvent::ToolFinished { .. } | AgentEvent::Usage(_) => {}
    }
}

enum Backend {
    Local(LocalBackend),
    Daemon(DaemonBackend),
}

/// Connects to fridayd, or builds an in-process agent on the same database.
/// `conversation` continues an existing conversation; `None` starts a new one.
async fn connect(
    local: bool,
    socket: &Path,
    config: Option<&Path>,
    store: Arc<Store>,
    conversation: Option<String>,
) -> Result<Backend> {
    if !local {
        match DaemonBackend::connect(socket, conversation.clone()).await {
            Ok(daemon) => return Ok(Backend::Daemon(daemon)),
            Err(_) => eprintln!("{}", dim("fridayd isn't running; using an in-process agent.")),
        }
    }
    let (config, _) = Config::load(config)?;
    let agent = friday_core::build_agent(&config, store)?;
    Ok(Backend::Local(LocalBackend { agent, conversation }))
}

impl Backend {
    fn describe(&self) -> String {
        match self {
            Backend::Local(local) => {
                let provider = local.agent.provider();
                format!("Friday (local, {} / {}).", provider.name(), provider.model())
            }
            Backend::Daemon(_) => "Friday (connected to fridayd).".into(),
        }
    }

    async fn turn(&mut self, text: &str, input: &mut Input) -> Result<()> {
        match self {
            Backend::Local(local) => local.turn(text, input).await,
            Backend::Daemon(daemon) => daemon.turn(text, input).await,
        }
    }

    /// The next message starts a new conversation.
    fn start_new(&mut self) {
        match self {
            Backend::Local(local) => local.conversation = None,
            Backend::Daemon(daemon) => daemon.start_new(),
        }
    }
}

struct LocalBackend {
    agent: Agent,
    conversation: Option<String>,
}

impl LocalBackend {
    async fn turn(&mut self, text: &str, input: &mut Input) -> Result<()> {
        let store = self
            .agent
            .store()
            .expect("build_agent always attaches the store")
            .clone();
        let id = match &self.conversation {
            Some(id) => id.clone(),
            None => store.create_conversation("cli")?.id,
        };
        self.conversation = Some(id.clone());
        // Reload each turn, in case fridayd or another `friday` added to it meanwhile.
        let mut session = Session::resume(&store, &id)?;
        let mut io = ConsoleIo { input };
        self.agent.run_turn(&mut session, text, &mut io).await?;
        Ok(())
    }
}

struct ConsoleIo<'a> {
    input: &'a mut Input,
}

#[async_trait]
impl TurnIo for ConsoleIo<'_> {
    async fn event(&mut self, event: AgentEvent) -> Result<()> {
        show(&event);
        Ok(())
    }

    async fn confirm(&mut self, tool: &str, input: &Value) -> Result<bool> {
        self.input.confirm(tool, input).await
    }
}

#[cfg(unix)]
use daemon::DaemonBackend;

#[cfg(unix)]
mod daemon {
    use std::path::Path;

    use anyhow::{Result, bail};
    use friday_core::AgentEvent;
    use friday_core::ipc::{self, ClientMessage, DaemonMessage};
    use tokio::io::BufReader;
    use tokio::net::UnixStream;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    use super::{Input, show};

    pub struct DaemonBackend {
        reader: BufReader<OwnedReadHalf>,
        writer: OwnedWriteHalf,
        /// Set by the daemon's `turn_started` once the first message creates it.
        conversation: Option<String>,
    }

    impl DaemonBackend {
        pub async fn connect(socket: &Path, conversation: Option<String>) -> Result<Self> {
            let (reader, writer) = UnixStream::connect(socket).await?.into_split();
            Ok(Self {
                reader: BufReader::new(reader),
                writer,
                conversation,
            })
        }

        pub fn start_new(&mut self) {
            self.conversation = None;
        }

        async fn next(&mut self) -> Result<DaemonMessage> {
            match ipc::recv(&mut self.reader).await? {
                Some(message) => Ok(message),
                None => bail!("fridayd closed the connection"),
            }
        }

        pub async fn status(&mut self) -> Result<String> {
            ipc::send(&mut self.writer, &ClientMessage::Status).await?;
            match self.next().await? {
                DaemonMessage::Status {
                    provider,
                    model,
                    version,
                    protocol,
                } => Ok(format!(
                    "fridayd {version} is running ({provider} / {model}, protocol {protocol})"
                )),
                other => bail!("unexpected reply: {other:?}"),
            }
        }

        pub async fn turn(&mut self, text: &str, input: &mut Input) -> Result<()> {
            let message = ClientMessage::Chat {
                conversation: self.conversation.clone(),
                text: text.into(),
                source: "cli".into(),
            };
            ipc::send(&mut self.writer, &message).await?;
            loop {
                match self.next().await? {
                    DaemonMessage::TurnStarted { conversation } => self.conversation = Some(conversation),
                    DaemonMessage::Text { text } => show(&AgentEvent::Text(text)),
                    DaemonMessage::ToolStarted { name, input } => show(&AgentEvent::ToolStarted { name, input }),
                    DaemonMessage::ToolFinished { name, ok } => show(&AgentEvent::ToolFinished { name, ok }),
                    DaemonMessage::ConfirmRequest {
                        tool,
                        input: tool_input,
                    } => {
                        let approve = input.confirm(&tool, &tool_input).await?;
                        ipc::send(&mut self.writer, &ClientMessage::Confirm { approve }).await?;
                    }
                    DaemonMessage::Done { .. } => return Ok(()),
                    DaemonMessage::Error { message } => bail!(message),
                    DaemonMessage::Status { .. }
                    | DaemonMessage::Conversations { .. }
                    | DaemonMessage::Conversation { .. }
                    | DaemonMessage::Event { .. }
                    | DaemonMessage::Ok => {}
                }
            }
        }
    }
}

#[cfg(not(unix))]
use daemon::DaemonBackend;

#[cfg(not(unix))]
mod daemon {
    use std::path::Path;

    use anyhow::{Result, bail};

    use super::Input;

    /// fridayd is macOS/Linux-only for now, so on Windows this never connects.
    pub struct DaemonBackend;

    impl DaemonBackend {
        pub async fn connect(_socket: &Path, _conversation: Option<String>) -> Result<Self> {
            bail!("fridayd is not available on this OS yet")
        }
        pub fn start_new(&mut self) {}
        pub async fn status(&mut self) -> Result<String> {
            unreachable!()
        }
        pub async fn turn(&mut self, _text: &str, _input: &mut Input) -> Result<()> {
            unreachable!()
        }
    }
}
