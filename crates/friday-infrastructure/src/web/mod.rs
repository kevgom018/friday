//! The web (docs/decisions/0022-web-access-built-in.md): a search service, and a reader that
//! fetches a page as text without ever reaching this computer or a private network.

mod guard;
mod reader;
mod tavily;
pub mod text;

pub use reader::HttpPageReader;
pub use tavily::Tavily;

use anyhow::{Context, Result};
use reqwest::Response;

/// Reads at most `most` bytes of an answer. Returns whether that was all of it.
async fn read_at_most(mut response: Response, most: usize) -> Result<(Vec<u8>, bool)> {
    let mut body = Vec::new();
    while let Some(piece) = response.chunk().await.context("the connection broke off")? {
        let room = most - body.len();
        if piece.len() > room {
            body.extend_from_slice(&piece[..room]);
            return Ok((body, false));
        }
        body.extend_from_slice(&piece);
    }
    Ok((body, true))
}
