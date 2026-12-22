//! The protocol between `fridayd` and its clients: one JSON object per line over a
//! local socket.
//!
//! A chat goes: client sends `chat`; the daemon streams `text` / `tool_*` messages,
//! possibly a `confirm_request` (the client answers with `confirm`), and ends with
//! `done` or `error`.

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Chat {
        session: String,
        text: String,
    },
    Confirm {
        approve: bool,
    },
    /// Forget a conversation and start fresh.
    Reset {
        session: String,
    },
    Status,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonMessage {
    Text {
        text: String,
    },
    ToolStarted {
        name: String,
        input: Value,
    },
    ToolFinished {
        name: String,
        ok: bool,
    },
    ConfirmRequest {
        tool: String,
        input: Value,
    },
    Done {
        text: String,
    },
    Error {
        message: String,
    },
    Status {
        provider: String,
        model: String,
        version: String,
    },
    Ok,
}

pub async fn send<W, T>(writer: &mut W, message: &T) -> Result<()>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await?;
    Ok(())
}

/// The next message, or `None` once the other side has closed the connection.
pub async fn recv<R, T>(reader: &mut R) -> Result<Option<T>>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(None);
        }
        if !line.trim().is_empty() {
            return serde_json::from_str(line.trim_end())
                .map(Some)
                .with_context(|| format!("bad message: {}", line.trim_end()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn messages_round_trip_over_a_pipe() {
        let (client, server) = tokio::io::duplex(1024);
        let (_, mut client_writer) = tokio::io::split(client);
        let (server_reader, _) = tokio::io::split(server);
        let mut server_reader = tokio::io::BufReader::new(server_reader);

        let sent = ClientMessage::Chat {
            session: "default".into(),
            text: "hi".into(),
        };
        send(&mut client_writer, &sent).await.unwrap();
        let received: ClientMessage = recv(&mut server_reader).await.unwrap().unwrap();
        assert_eq!(received, sent);
    }

    #[test]
    fn wire_shape_is_tagged() {
        let wire = serde_json::to_value(DaemonMessage::ConfirmRequest {
            tool: "save_note".into(),
            input: json!({}),
        })
        .unwrap();
        assert_eq!(
            wire,
            json!({"type": "confirm_request", "tool": "save_note", "input": {}})
        );
    }
}
