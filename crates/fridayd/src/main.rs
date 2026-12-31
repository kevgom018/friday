//! `fridayd`: the long-running Friday process. It owns the agent and the database, and
//! serves clients (the `friday` CLI, the desktop app, later voice) over a local socket that
//! only your user can open. Protocol: docs/ipc-protocol.md.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use friday_domain::integrations::Account;
use friday_infrastructure::accounts::{self, Accounts, google};
use friday_infrastructure::paths;
use friday_infrastructure::secrets::Keychain;
use friday_infrastructure::settings::TomlSettings;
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
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Read one of the user's accounts for the daemon, which starts this itself.
    #[command(name = accounts::SERVE, hide = true)]
    ServeAccount { account: String },
    /// Compare what's in Google with what Friday has, in numbers. Changes nothing.
    #[command(hide = true)]
    CheckGoogle,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    match args.command {
        // Without a log: it could quote what it reads.
        Some(Command::ServeAccount { account }) => return accounts::run(Account::parse(&account)?).await,
        Some(Command::CheckGoogle) => {
            let settings = TomlSettings::locate(args.config.as_deref())?;
            let accounts = Accounts::new(Arc::new(Keychain::open()), Arc::new(settings));
            println!("{}", google::check(&accounts, &paths::database_file()?).await?);
            return Ok(());
        }
        None => {}
    }
    tracing_subscriber::fmt()
        // launchd and systemd both keep stderr (packaging/).
        .with_writer(std::io::stderr)
        .with_env_filter(log_filter()?)
        .init();
    let friday = friday_core::Friday::open(args.config.as_deref())?;
    let socket = match args.socket {
        Some(socket) => socket,
        None => friday_infrastructure::paths::socket_path()?,
    };
    server::run(friday, socket).await
}

fn log_filter() -> Result<EnvFilter> {
    let chosen = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // The MCP library logs what servers send, which may be someone's email, at `debug`.
    Ok(chosen.add_directive("rmcp=warn".parse()?))
}

#[cfg(unix)]
mod server {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::Arc;

    use anyhow::{Context, Result, bail};
    use friday_core::{Connection, Friday};
    use friday_protocol::{self as protocol, ClientMessage, Malformed};
    use tokio::io::BufReader;
    use tokio::net::{UnixListener, UnixStream};
    use tokio::signal::unix::{SignalKind, signal};

    pub async fn run(friday: Arc<Friday>, socket: PathBuf) -> Result<()> {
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
        // Only now: clients can connect, and see "loading", while macOS asks about the key.
        friday.load_in_background();

        let mut terminate = signal(SignalKind::terminate())?;
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = accepted?;
                    let friday = friday.clone();
                    tokio::spawn(async move {
                        if let Err(err) = serve(friday, stream).await {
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

    /// Carries messages between a socket and its [`Connection`], until the client leaves.
    async fn serve(friday: Arc<Friday>, stream: UnixStream) -> Result<()> {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        let (mut connection, mut outgoing) = Connection::open(friday);
        let read = async {
            while let Some(message) = protocol::recv::<_, ClientMessage>(&mut reader).await? {
                match message {
                    Ok(message) => connection.handle(message).await,
                    Err(Malformed(why)) => connection.malformed(&why),
                }
            }
            Ok(())
        };
        let write = async {
            while let Some(message) = outgoing.recv().await {
                protocol::send(&mut writer, &message).await?;
            }
            Ok(())
        };
        tokio::select! {
            result = read => result,
            result = write => result,
        }
    }
}

#[cfg(not(unix))]
mod server {
    use std::path::PathBuf;
    use std::sync::Arc;

    use anyhow::{Result, bail};
    use friday_core::Friday;

    pub async fn run(_friday: Arc<Friday>, _socket: PathBuf) -> Result<()> {
        bail!("fridayd runs on macOS and Linux for now; Windows support is planned for a later phase")
    }
}
