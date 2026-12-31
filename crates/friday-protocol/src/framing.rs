//! One JSON object per line.

use anyhow::Result;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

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

/// A line that isn't a message of the expected kind. The connection is still good.
#[derive(Debug)]
pub struct Malformed(pub String);

/// The next message, or `None` once the other side has closed the connection. A line that
/// can't be understood is returned as [`Malformed`], for the caller to answer.
pub async fn recv<R, T>(reader: &mut R) -> Result<Option<Result<T, Malformed>>>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).await? == 0 {
            return Ok(None);
        }
        let text = line.trim_ascii();
        if !text.is_empty() {
            // The parser's message, not the line, which may hold something private.
            return Ok(Some(
                serde_json::from_slice(text).map_err(|err| Malformed(err.to_string())),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ClientMessage;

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
            key: None,
        };
        send(&mut client_writer, &sent).await.unwrap();
        let received: ClientMessage = recv(&mut server_reader).await.unwrap().unwrap().unwrap();
        assert_eq!(received, sent);
    }

    #[tokio::test]
    async fn a_bad_line_does_not_end_the_conversation() {
        let mut lines: &[u8] = b"nonsense\n\n{\"type\": \"nope\"}\n\xff\n{\"type\": \"status\"}\n";
        for _ in 0..3 {
            assert!(recv::<_, ClientMessage>(&mut lines).await.unwrap().unwrap().is_err());
        }
        let last: ClientMessage = recv(&mut lines).await.unwrap().unwrap().unwrap();
        assert_eq!(last, ClientMessage::Status);
        assert!(recv::<_, ClientMessage>(&mut lines).await.unwrap().is_none());
    }
}
