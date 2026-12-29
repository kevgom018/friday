//! The protocol between `fridayd` and its clients: one JSON object per line over a
//! local socket. docs/ipc-protocol.md is the reference; keep it in step with this file.
//!
//! A chat goes: client sends `chat`; the daemon answers `turn_started` with the
//! conversation id, streams `text` / `tool_*` messages, possibly a `confirm_request` (the
//! client answers with `confirm`), and ends with `done` or `error`. Other requests get
//! one reply. After `subscribe`, the connection only receives `event` messages.

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::store::{ConversationSummary, TranscriptItem};

/// Bumped when a message changes incompatibly; clients can check it in `status`.
pub const PROTOCOL_VERSION: u32 = 2;

fn default_source() -> String {
    "cli".into()
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    /// Say something. Without `conversation`, starts a new one recorded as from `source`.
    Chat {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation: Option<String>,
        text: String,
        #[serde(default = "default_source")]
        source: String,
    },
    /// The answer to a `confirm_request`.
    Confirm {
        approve: bool,
    },
    /// Newest activity first.
    ListConversations {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        #[serde(default)]
        include_archived: bool,
    },
    /// One conversation's transcript. `conversation` may be a unique id prefix.
    GetConversation {
        conversation: String,
    },
    RenameConversation {
        conversation: String,
        title: String,
    },
    ArchiveConversation {
        conversation: String,
        #[serde(default = "yes")]
        archived: bool,
    },
    /// Turn this connection into a stream of `event` messages about all activity.
    Subscribe,
    Status,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DaemonMessage {
    /// The first reply to `chat`: which conversation the turn belongs to.
    TurnStarted {
        conversation: String,
    },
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
        protocol: u32,
    },
    Conversations {
        items: Vec<ConversationSummary>,
    },
    Conversation {
        summary: ConversationSummary,
        transcript: Vec<TranscriptItem>,
    },
    Event {
        event: Event,
    },
    Ok,
}

/// Something that happened in the daemon, sent to every subscriber.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    TurnStarted {
        conversation: String,
        text: String,
        source: String,
    },
    Text {
        conversation: String,
        text: String,
    },
    ToolStarted {
        conversation: String,
        name: String,
        input: Value,
    },
    ToolFinished {
        conversation: String,
        name: String,
        ok: bool,
    },
    /// Friday is waiting for the client that started the turn to approve a tool.
    ConfirmRequested {
        conversation: String,
        tool: String,
        input: Value,
    },
    TurnFinished {
        conversation: String,
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Created, renamed, archived, or new messages saved: refresh it in lists.
    ConversationUpdated {
        conversation: ConversationSummary,
    },
    /// This subscriber fell behind and missed events; refetch what it shows.
    Lagged {
        missed: u64,
    },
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
            conversation: None,
            text: "hi".into(),
            source: "cli".into(),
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

    #[test]
    fn optional_fields_have_defaults() {
        let chat: ClientMessage = serde_json::from_value(json!({"type": "chat", "text": "hi"})).unwrap();
        assert_eq!(
            chat,
            ClientMessage::Chat {
                conversation: None,
                text: "hi".into(),
                source: "cli".into()
            }
        );
        let archive: ClientMessage =
            serde_json::from_value(json!({"type": "archive_conversation", "conversation": "ab12"})).unwrap();
        assert!(matches!(
            archive,
            ClientMessage::ArchiveConversation { archived: true, .. }
        ));
        let list: ClientMessage = serde_json::from_value(json!({"type": "list_conversations"})).unwrap();
        assert!(matches!(list, ClientMessage::ListConversations { limit: None, .. }));
    }

    #[test]
    fn events_nest_inside_event_messages() {
        let wire = serde_json::to_value(DaemonMessage::Event {
            event: Event::TurnFinished {
                conversation: "c1".into(),
                ok: true,
                error: None,
            },
        })
        .unwrap();
        assert_eq!(
            wire,
            json!({"type": "event", "event": {"kind": "turn_finished", "conversation": "c1", "ok": true}})
        );
    }
}
