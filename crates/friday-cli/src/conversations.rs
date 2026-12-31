//! `history`, `show`, `rename`, `archive`, `unarchive`, `delete` and `stop`.

use std::io::Write;

use anyhow::Result;
use friday_protocol::{ClientMessage, DaemonMessage};

use crate::link::{Link, Place, expect_ok, unexpected};
use crate::render;

pub async fn history(place: &Place, search: Option<String>, limit: u32, all: bool) -> Result<()> {
    let list = ClientMessage::ListConversations {
        limit: Some(limit),
        search,
        include_archived: all,
    };
    match Link::open(place).await?.request(list).await? {
        DaemonMessage::Conversations { items } => {
            if items.is_empty() {
                println!("No conversations yet.");
            }
            for conversation in &items {
                println!("{}", render::conversation_line(conversation));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn show(place: &Place, conversation: String) -> Result<()> {
    let get = ClientMessage::GetConversation { conversation };
    match Link::open(place).await?.request(get).await? {
        DaemonMessage::Conversation {
            summary,
            transcript,
            unfinished,
            active_turn,
        } => {
            render::print_transcript(&summary, &transcript, None);
            if let Some(turn) = active_turn {
                // One that carries on has its question in the transcript already.
                if unfinished.as_deref() != Some(turn.text.trim()) {
                    println!("you> {}", turn.text);
                }
                println!("{}", render::dim("  … Friday is working on it"));
            } else if unfinished.is_some() {
                let id = render::short(&summary.id);
                println!(
                    "{}",
                    render::dim(&format!("  … not finished; `friday retry {id}` carries on"))
                );
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn rename(place: &Place, conversation: String, title: String) -> Result<()> {
    let rename = ClientMessage::RenameConversation { conversation, title };
    expect_ok(&mut Link::open(place).await?, rename).await?;
    println!("Renamed.");
    Ok(())
}

pub async fn set_archived(place: &Place, conversation: String, archived: bool) -> Result<()> {
    let archive = ClientMessage::ArchiveConversation { conversation, archived };
    expect_ok(&mut Link::open(place).await?, archive).await?;
    println!("{}", if archived { "Archived." } else { "Unarchived." });
    Ok(())
}

pub async fn delete(place: &Place, mut conversation: String, yes: bool) -> Result<()> {
    let mut link = Link::open(place).await?;
    if !yes {
        // A few letters of an id are easy to get wrong, so show which one it is.
        match link.request(ClientMessage::GetConversation { conversation }).await? {
            DaemonMessage::Conversation { summary, .. } => {
                println!("{}", render::conversation_line(&summary));
                conversation = summary.id;
            }
            other => return unexpected(other),
        }
        print!("Delete it for good? [y/N] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer)?;
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            println!("Kept.");
            return Ok(());
        }
    }
    expect_ok(&mut link, ClientMessage::DeleteConversation { conversation }).await?;
    println!("Deleted.");
    Ok(())
}

pub async fn stop(place: &Place, conversation: String) -> Result<()> {
    let mut daemon = Link::running(place).await?;
    expect_ok(&mut daemon, ClientMessage::CancelTurn { conversation }).await?;
    println!("Stopped. Nothing of that turn was saved.");
    Ok(())
}
