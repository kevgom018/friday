//! The line to Friday: `fridayd` over its socket, or Friday running in this process when the
//! daemon isn't. Both speak the same messages, so no command has to care which one it has.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use friday_core::{Caller, Connection, Friday};
#[cfg(unix)]
use friday_protocol::ConnectError;
use friday_protocol::{ClientMessage, DaemonMessage};
use tokio::sync::mpsc;

/// How this client signs its turns and approvals.
pub const SOURCE: &str = "cli";

/// Where to look for Friday.
pub struct Place {
    pub socket: PathBuf,
    /// Whether `--socket` chose it.
    pub socket_given: bool,
    pub config: Option<PathBuf>,
}

pub enum Link {
    #[cfg(unix)]
    Daemon(friday_protocol::Client),
    Local(Connection, mpsc::UnboundedReceiver<DaemonMessage>),
}

impl Link {
    /// `None` when the daemon isn't running. One that runs but can't be used is an error:
    /// quietly working around it would hide that it needs an update.
    #[cfg(unix)]
    pub async fn daemon(socket: &Path) -> Result<Option<Self>> {
        match friday_protocol::Client::connect(socket).await {
            Ok(client) => Ok(Some(Self::Daemon(client))),
            Err(ConnectError::NotRunning) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// The daemon runs on macOS and Linux only for now.
    #[cfg(not(unix))]
    pub async fn daemon(_socket: &Path) -> Result<Option<Self>> {
        Ok(None)
    }

    pub fn local(config: Option<&Path>) -> Result<Self> {
        let (connection, messages) = Connection::open(Friday::open(config)?, Caller::Local);
        Ok(Self::Local(connection, messages))
    }

    /// The daemon if it's running, else this process.
    pub async fn open(place: &Place) -> Result<Self> {
        match Self::daemon(&place.socket).await? {
            Some(daemon) => Ok(daemon),
            None => Self::local(place.config.as_deref()),
        }
    }

    /// For what only a running daemon can do.
    pub async fn running(place: &Place) -> Result<Self> {
        match Self::daemon(&place.socket).await? {
            Some(daemon) => Ok(daemon),
            None => bail!("fridayd isn't running; start it with `friday daemon start`"),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(..))
    }

    pub async fn send(&mut self, message: ClientMessage) -> Result<()> {
        match self {
            #[cfg(unix)]
            Self::Daemon(client) => client.send(&message).await,
            Self::Local(connection, _) => {
                connection.handle(message).await;
                Ok(())
            }
        }
    }

    /// The next message. Safe to abandon in a `select!`: nothing is lost.
    pub async fn next(&mut self) -> Result<DaemonMessage> {
        match self {
            #[cfg(unix)]
            Self::Daemon(client) => client.next().await,
            Self::Local(_, messages) => match messages.recv().await {
                Some(message) => Ok(message),
                None => bail!("Friday stopped"),
            },
        }
    }

    /// For messages that get one reply. An `error` reply becomes this function's error.
    pub async fn request(&mut self, message: ClientMessage) -> Result<DaemonMessage> {
        self.send(message).await?;
        match self.next().await? {
            DaemonMessage::Error { message } => bail!(message),
            reply => Ok(reply),
        }
    }
}

/// Expects `ok`.
pub async fn expect_ok(link: &mut Link, message: ClientMessage) -> Result<()> {
    match link.request(message).await? {
        DaemonMessage::Ok => Ok(()),
        other => unexpected(other),
    }
}

/// For a reply of the wrong kind, which only a bug or a version mismatch can cause.
pub fn unexpected<T>(reply: DaemonMessage) -> Result<T> {
    bail!("unexpected reply: {reply:?}")
}
