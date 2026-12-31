//! Tools that need nothing outside this computer.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::Local;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use friday_application::ports::{Tool, ToolContext, ToolOutput, ToolSpec};
use friday_domain::approvals::Permission;

fn spec(name: &str, description: &str, input_schema: Value) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema,
    }
}

fn no_input() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub struct CurrentTime;

#[async_trait]
impl Tool for CurrentTime {
    fn spec(&self) -> ToolSpec {
        spec(
            "get_current_time",
            "Get the current local date, time, weekday and UTC offset on the user's computer.",
            no_input(),
        )
    }

    async fn call(&self, _input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        Ok(Local::now()
            .format("%A, %B %-d, %Y, %H:%M:%S (UTC%:z)")
            .to_string()
            .into())
    }
}

pub struct SystemInfo;

#[async_trait]
impl Tool for SystemInfo {
    fn spec(&self) -> ToolSpec {
        spec(
            "get_system_info",
            "Get the operating system and CPU architecture Friday is running on, and Friday's version.",
            no_input(),
        )
    }

    async fn call(&self, _input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        Ok(json!({
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "friday_version": env!("CARGO_PKG_VERSION"),
        })
        .to_string()
        .into())
    }
}

/// Appends to a Markdown notes file. Asks first, to exercise the confirmation flow
/// every side-effecting tool will use.
pub struct SaveNote {
    path: PathBuf,
}

impl SaveNote {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

#[async_trait]
impl Tool for SaveNote {
    fn spec(&self) -> ToolSpec {
        spec(
            "save_note",
            "Save a short note for the user to their notes file, for things they ask you to remember.",
            json!({
                "type": "object",
                "properties": { "text": { "type": "string", "description": "The note, in one or two sentences." } },
                "required": ["text"],
                "additionalProperties": false,
            }),
        )
    }

    fn permission(&self, _input: &Value, _context: &ToolContext) -> Permission {
        Permission::Ask("It adds to your notes file.".into())
    }

    async fn call(&self, input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        let Some(text) = input.get("text").and_then(Value::as_str).map(str::trim) else {
            bail!("`text` is required");
        };
        if text.is_empty() {
            bail!("`text` is empty");
        }
        if let Some(dir) = self.path.parent() {
            tokio::fs::create_dir_all(dir).await?;
        }
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .await
            .with_context(|| format!("could not open {}", self.path.display()))?;
        let line = format!(
            "- [{}] {}\n",
            Local::now().format("%Y-%m-%d %H:%M"),
            text.replace('\n', " ")
        );
        file.write_all(line.as_bytes()).await?;
        Ok("Saved.".into())
    }
}

pub struct ReadNotes {
    path: PathBuf,
}

impl ReadNotes {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

#[async_trait]
impl Tool for ReadNotes {
    fn spec(&self) -> ToolSpec {
        spec(
            "read_notes",
            "Read the most recent notes the user asked you to save, newest last.",
            json!({
                "type": "object",
                "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "How many notes, default 20." } },
                "additionalProperties": false,
            }),
        )
    }

    async fn call(&self, input: Value, _context: &ToolContext) -> Result<ToolOutput> {
        let limit = input.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 200) as usize;
        let text = match tokio::fs::read_to_string(&self.path).await {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok("No notes yet.".into()),
            Err(err) => return Err(err).with_context(|| format!("could not read {}", self.path.display())),
        };
        let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
        if lines.is_empty() {
            return Ok("No notes yet.".into());
        }
        Ok(lines[lines.len().saturating_sub(limit)..].join("\n").into())
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::conversations::ConversationId;

    use super::*;

    #[tokio::test]
    async fn notes_round_trip() {
        let dir = std::env::temp_dir().join(format!("friday-notes-test-{}", std::process::id()));
        let path = dir.join("notes.md");
        let _ = tokio::fs::remove_dir_all(&dir).await;

        let context = ToolContext::new(ConversationId::new());
        let read = ReadNotes::new(path.clone());
        assert_eq!(read.call(json!({}), &context).await.unwrap().text, "No notes yet.");

        let save = SaveNote::new(path.clone());
        assert!(matches!(save.permission(&json!({}), &context), Permission::Ask(_)));
        save.call(json!({"text": "first"}), &context).await.unwrap();
        save.call(json!({"text": "second"}), &context).await.unwrap();
        assert!(save.call(json!({"text": "  "}), &context).await.is_err());

        let last = read.call(json!({"limit": 1}), &context).await.unwrap().text;
        assert!(last.ends_with("second"), "{last}");
        assert!(!last.contains("first"));

        tokio::fs::remove_dir_all(&dir).await.unwrap();
    }
}
