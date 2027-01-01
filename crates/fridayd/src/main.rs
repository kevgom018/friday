//! `fridayd`: the long-running Friday process. It owns the agent and the database, and
//! serves clients (the `friday` CLI, the desktop app, later voice) over a local socket that
//! only your user can open. Protocol: docs/ipc-protocol.md.

#[cfg(unix)]
mod remote;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use friday_domain::integrations::Account;
use friday_domain::settings::SettingsRepository;
use friday_infrastructure::accounts::{self, Accounts, google, mac_mail};
use friday_infrastructure::backups::{Files, restore};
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
    /// Try to read an account of the Mail app, and say how it went in numbers. Changes nothing.
    #[command(hide = true)]
    CheckMail {
        /// The account's number. Without it, lists them.
        number: Option<usize>,
        /// A word to look for.
        word: Option<String>,
    },
}

/// Why the daemon stopped.
enum Ended {
    /// It was told to.
    ForGood,
    /// A backup has to take the place of the database, which nothing may be using then.
    ToRestart,
}

fn main() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let ended = runtime.block_on(run())?;
    // Something may still wait for an answer about the keychain. It isn't waited for.
    runtime.shutdown_timeout(Duration::from_secs(2));
    match ended {
        Ended::ForGood => Ok(()),
        Ended::ToRestart => start_again(),
    }
}

/// Becomes a new `fridayd` with the same arguments. It keeps its process id, so whatever watches over
/// it (launchd, systemd) sees one that never stopped.
#[cfg(unix)]
fn start_again() -> Result<()> {
    use std::os::unix::process::CommandExt;
    let program = std::env::current_exe()?;
    // `exec` replaces this process, so it only returns if that failed.
    let failed = std::process::Command::new(program)
        .args(std::env::args_os().skip(1))
        .exec();
    Err(anyhow::Error::from(failed).context("could not start again"))
}

#[cfg(not(unix))]
fn start_again() -> Result<()> {
    Ok(())
}

async fn run() -> Result<Ended> {
    let args = Args::parse();
    match args.command {
        // Without a log: it could quote what it reads.
        Some(Command::ServeAccount { account }) => {
            accounts::run(Account::parse(&account)?).await?;
            return Ok(Ended::ForGood);
        }
        Some(Command::CheckGoogle) => {
            let settings = TomlSettings::locate(args.config.as_deref())?;
            let accounts = Accounts::new(Arc::new(Keychain::open()), Arc::new(settings));
            println!("{}", google::check(&accounts, &paths::database_file()?).await?);
            return Ok(Ended::ForGood);
        }
        Some(Command::CheckMail { number, word }) => {
            let settings = TomlSettings::locate(args.config.as_deref())?.load().await?;
            println!("{}", mac_mail::check(&settings.mail, number, word.as_deref()).await?);
            return Ok(Ended::ForGood);
        }
        None => {}
    }
    tracing_subscriber::fmt()
        // launchd and systemd both keep stderr (packaging/).
        .with_writer(std::io::stderr)
        .with_env_filter(log_filter()?)
        .init();
    let socket = match args.socket {
        Some(socket) => socket,
        None => friday_infrastructure::paths::socket_path()?,
    };
    // Before anything touches the data, which may be another daemon's.
    server::expect_to_be_the_only_one(&socket).await?;
    restore::finish(&Files::locate(args.config.as_deref())?).context("could not restore the backup")?;
    let friday = friday_core::Friday::open(args.config.as_deref())?;
    server::run(friday, socket).await
}

fn log_filter() -> Result<EnvFilter> {
    let chosen = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // The MCP library logs what servers send, which may be someone's email, at `debug`. The others would
    // log what devices send, with their tokens.
    let quiet = [
        "rmcp=warn",
        "tungstenite=warn",
        "tokio_tungstenite=warn",
        "hyper=info",
        "hyper_util=info",
        "axum=info",
        // And these what goes to the cloud copy. It's encrypted, but nobody needs it in a log.
        "tokio_postgres=info",
        "rustls=info",
    ];
    quiet
        .into_iter()
        .try_fold(chosen, |filter, directive| Ok(filter.add_directive(directive.parse()?)))
}

#[cfg(unix)]
mod server {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use anyhow::{Context, Result, bail};
    use friday_core::{Caller, Connection, Friday};
    use friday_protocol::{self as protocol, ClientMessage, Malformed};
    use tokio::io::BufReader;
    use tokio::net::{UnixListener, UnixStream};
    use tokio::signal::unix::{SignalKind, signal};

    use crate::Ended;

    /// How long the last replies get to arrive before Friday starts again.
    const GOODBYE: Duration = Duration::from_millis(200);

    pub async fn expect_to_be_the_only_one(socket: &Path) -> Result<()> {
        if socket.exists() && UnixStream::connect(socket).await.is_ok() {
            bail!("fridayd is already running at {}", socket.display());
        }
        Ok(())
    }

    pub async fn run(friday: Arc<Friday>, socket: PathBuf) -> Result<Ended> {
        if let Some(dir) = socket.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        }
        if socket.exists() {
            expect_to_be_the_only_one(&socket).await?;
            std::fs::remove_file(&socket)?; // left over from a crash
        }
        let listener =
            UnixListener::bind(&socket).with_context(|| format!("could not listen on {}", socket.display()))?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        tracing::info!("listening on {}", socket.display());
        // Only now: clients can connect, and see "loading", while macOS asks about the key.
        friday.load_in_background();
        tokio::spawn(crate::remote::keep_listening(friday.clone()));
        tokio::spawn(friday.notifications().clone().keep_notifying());
        let cloud = friday.cloud().clone();
        tokio::spawn(async move { cloud.keep_up_to_date().await });

        let mut terminate = signal(SignalKind::terminate())?;
        let ended = loop {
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
                _ = tokio::signal::ctrl_c() => break Ended::ForGood,
                _ = terminate.recv() => break Ended::ForGood,
                _ = friday.restart_needed() => {
                    tokio::time::sleep(GOODBYE).await;
                    break Ended::ToRestart;
                }
            }
        };
        tracing::info!("shutting down");
        let _ = std::fs::remove_file(&socket);
        Ok(ended)
    }

    /// Carries messages between a socket and its [`Connection`], until the client leaves.
    async fn serve(friday: Arc<Friday>, stream: UnixStream) -> Result<()> {
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        let (mut connection, mut outgoing) = Connection::open(friday, Caller::Local);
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
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use anyhow::{Result, bail};
    use friday_core::Friday;

    use crate::Ended;

    pub async fn expect_to_be_the_only_one(_socket: &Path) -> Result<()> {
        Ok(())
    }

    pub async fn run(_friday: Arc<Friday>, _socket: PathBuf) -> Result<Ended> {
        bail!("fridayd runs on macOS and Linux for now; Windows support is planned for a later phase")
    }
}
