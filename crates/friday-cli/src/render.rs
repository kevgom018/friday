//! How things look in a terminal.

use std::io::{IsTerminal, Write};

use anyhow::Result;
use friday_protocol::{ConversationSummary, TranscriptItem};

pub fn prompt(text: &str) {
    print!("{text}");
    let _ = std::io::stdout().flush();
}

/// Asks for a line.
pub fn visible(question: &str) -> Result<String> {
    prompt(question);
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Asks for something that mustn't appear on the screen, or reads a line that was piped in.
pub fn secret(question: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        return Ok(rpassword::prompt_password(question)?);
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line)
}

/// Grey in a terminal, plain when piped to a file or another program.
pub fn dim(text: &str) -> String {
    if std::io::stdout().is_terminal() {
        format!("\x1b[2m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// What to say when a model on this computer answers.
pub fn stands_in(model: &str, instead_of: &str) -> String {
    format!("{instead_of} can't be reached, so {model} on this computer answers")
}

/// The start of an id: enough to be unique, short enough to type.
pub fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// An RFC 3339 UTC time as local `YYYY-MM-DD HH:MM`.
pub fn local_time(utc: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(utc)
        .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| utc.to_string())
}

pub fn conversation_line(conversation: &ConversationSummary) -> String {
    format!(
        "{}  {}  {:>4} msgs  {}{}",
        short(&conversation.id),
        dim(&local_time(&conversation.updated_at)),
        conversation.message_count,
        conversation.title.as_deref().unwrap_or("(untitled)"),
        if conversation.archived { " [archived]" } else { "" },
    )
}

/// Prints a conversation, or only its last `tail` lines.
pub fn print_transcript(summary: &ConversationSummary, items: &[TranscriptItem], tail: Option<usize>) {
    let title = summary.title.as_deref().unwrap_or("(untitled)");
    let heading = format!(
        "── {title} ({}, {})",
        short(&summary.id),
        local_time(&summary.created_at)
    );
    println!("{}", dim(&heading));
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
            } => println!("{}", dim(&format!("  · failed: {output}"))),
            TranscriptItem::ToolResult { .. } => {}
        }
    }
}
