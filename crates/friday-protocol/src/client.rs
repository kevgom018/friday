//! A client's side of the socket. The CLI and the desktop app both talk to `fridayd`
//! through this.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::framing::{self, Malformed};
use crate::{ClientMessage, DaemonMessage, PROTOCOL_VERSION};

pub struct Client {
    writer: OwnedWriteHalf,
    messages: mpsc::UnboundedReceiver<Result<DaemonMessage>>,
    reading: JoinHandle<()>,
}

/// Why there's no connection.
#[derive(Debug)]
pub enum ConnectError {
    /// Nothing answers on the socket.
    NotRunning,
    /// The daemon speaks another version of the protocol.
    WrongVersion { daemon: u32 },
    /// It answers, but not as expected.
    Broken(anyhow::Error),
}

impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str("fridayd isn't running"),
            Self::WrongVersion { daemon } if *daemon < PROTOCOL_VERSION => write!(
                f,
                "fridayd is older than this program (protocol {daemon}, not {PROTOCOL_VERSION}); \
                 update it with scripts/install.sh"
            ),
            Self::WrongVersion { daemon } => write!(
                f,
                "fridayd is newer than this program (protocol {daemon}, not {PROTOCOL_VERSION}); \
                 update with scripts/install.sh"
            ),
            Self::Broken(err) => write!(f, "fridayd isn't answering properly: {err:#}"),
        }
    }
}

impl std::error::Error for ConnectError {}

impl Drop for Client {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

impl Client {
    /// Connects, and checks that both sides speak the same version.
    pub async fn connect(socket: &Path) -> Result<Self, ConnectError> {
        let stream = match UnixStream::connect(socket).await {
            Ok(stream) => stream,
            Err(_) => return Err(ConnectError::NotRunning),
        };
        let (reader, mut writer) = stream.into_split();
        let mut reader = BufReader::new(reader);
        let daemon = version(&mut reader, &mut writer).await.map_err(ConnectError::Broken)?;
        if daemon != PROTOCOL_VERSION {
            return Err(ConnectError::WrongVersion { daemon });
        }
        let (sender, messages) = mpsc::unbounded_channel();
        // A task of its own does the reading. If `next` read the socket directly, abandoning
        // it halfway (in a `select!`) could lose part of a line.
        let reading = tokio::spawn(async move {
            loop {
                let message = match framing::recv(&mut reader).await {
                    Ok(None) => return,
                    Ok(Some(Ok(message))) => Ok(message),
                    // A newer daemon may say things this client doesn't know yet.
                    Ok(Some(Err(Malformed(why)))) => {
                        tracing::debug!("skipped a message from fridayd: {why}");
                        continue;
                    }
                    Err(err) => Err(err),
                };
                let failed = message.is_err();
                if sender.send(message).is_err() || failed {
                    return;
                }
            }
        });
        Ok(Self {
            writer,
            messages,
            reading,
        })
    }

    pub async fn send(&mut self, message: &ClientMessage) -> Result<()> {
        framing::send(&mut self.writer, message).await
    }

    /// The next message. Safe to abandon in a `select!`: nothing is lost.
    pub async fn next(&mut self) -> Result<DaemonMessage> {
        match self.messages.recv().await {
            Some(message) => message,
            None => bail!("fridayd closed the connection"),
        }
    }

    /// For messages that get one reply. An `error` reply becomes this function's error.
    pub async fn request(&mut self, message: &ClientMessage) -> Result<DaemonMessage> {
        self.send(message).await?;
        match self.next().await? {
            DaemonMessage::Error { message } => bail!(message),
            reply => Ok(reply),
        }
    }
}

/// Asks for only the version, which every version of `status` has.
async fn version(reader: &mut BufReader<OwnedReadHalf>, writer: &mut OwnedWriteHalf) -> Result<u32> {
    #[derive(Deserialize)]
    struct Version {
        protocol: u32,
    }
    framing::send(writer, &ClientMessage::Status).await?;
    let reply = framing::recv::<_, Version>(reader)
        .await?
        .context("it closed the connection")?;
    match reply {
        Ok(Version { protocol }) => Ok(protocol),
        Err(Malformed(why)) => bail!("{why}"),
    }
}
