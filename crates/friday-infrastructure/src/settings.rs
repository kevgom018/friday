//! `friday.toml`: the settings file. Edits go through `toml_edit`, which keeps the user's
//! comments and layout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use async_trait::async_trait;
use friday_domain::Change;
use friday_domain::settings::{Settings, SettingsChanges, SettingsRepository};
use toml_edit::{DocumentMut, Item, Table, value};

use crate::paths;

/// The annotated template, which also documents every option.
pub const EXAMPLE: &str = include_str!("../../../friday.example.toml");

pub struct TomlSettings {
    path: PathBuf,
}

pub fn parse(text: &str) -> Result<Settings> {
    let settings: Settings = toml::from_str(text)?;
    settings.check()?;
    Ok(settings)
}

impl TomlSettings {
    /// `path` if given, else `$FRIDAY_CONFIG`, else the standard location.
    pub fn locate(path: Option<&Path>) -> Result<Self> {
        let path = match (path, std::env::var_os("FRIDAY_CONFIG")) {
            (Some(path), _) => path.to_path_buf(),
            (None, Some(path)) => PathBuf::from(path),
            (None, None) => paths::config_file()?,
        };
        Ok(Self { path })
    }

    fn read(&self) -> Result<Option<String>> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok(Some(text)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err).with_context(|| format!("could not read {}", self.path.display())),
        }
    }

    fn parse_file(&self, text: &str) -> Result<Settings> {
        parse(text).with_context(|| format!("invalid config in {}", self.path.display()))
    }

    /// Writes beside the file and renames over it, so a crash can't leave half a config.
    fn write(&self, text: &str) -> Result<()> {
        // Follow a symlink (a dotfiles setup) instead of replacing it with a plain file.
        let target = std::fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        let failed = || format!("could not write {}", target.display());
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).with_context(failed)?;
        }
        let draft = target.with_extension("toml.new");
        std::fs::write(&draft, text).with_context(failed)?;
        if let Ok(existing) = std::fs::metadata(&target) {
            std::fs::set_permissions(&draft, existing.permissions()).with_context(failed)?;
        }
        std::fs::rename(&draft, &target).with_context(failed)
    }
}

/// `document[name]` as a table, created if missing.
fn table<'a>(parent: &'a mut Table, name: &str) -> Result<&'a mut Table> {
    let item = parent.entry(name).or_insert_with(|| Item::Table(Table::new()));
    if item.is_inline_table() {
        let inline = std::mem::take(item).into_table();
        *item = inline.map(Item::Table).unwrap_or_default();
    }
    item.as_table_mut()
        .with_context(|| format!("`{name}` in the config is not a table"))
}

/// Sets a value and keeps the comments around it: the one above belongs to the key, the one
/// after to the value.
fn set(table: &mut Table, key: &str, text: &str) {
    let mut new = value(text);
    match table.get_mut(key) {
        Some(current) => {
            if let (Some(old), Some(new)) = (current.as_value(), new.as_value_mut()) {
                *new.decor_mut() = old.decor().clone();
            }
            *current = new;
        }
        None => {
            table.insert(key, new);
        }
    }
}

fn change(table: &mut Table, key: &str, change: &Change<String>) {
    match change {
        Change::Keep => {}
        Change::Clear => {
            table.remove(key);
        }
        Change::Set(text) => set(table, key, text),
    }
}

#[async_trait]
impl SettingsRepository for TomlSettings {
    async fn load(&self) -> Result<Settings> {
        match self.read()? {
            Some(text) => self.parse_file(&text),
            None => Ok(Settings::default()),
        }
    }

    async fn edit(&self, changes: &SettingsChanges) -> Result<Settings> {
        // With no file yet, start from the annotated example, not a bare one.
        let text = self.read()?.unwrap_or_else(|| EXAMPLE.to_string());
        self.parse_file(&text)?.edited(changes)?;

        let mut document: DocumentMut = text.parse().context("invalid config")?;
        let root = document.as_table_mut();
        if let Some(name) = &changes.default_provider {
            set(root, "default_provider", name);
        }
        change(root, "private_provider", &changes.private_provider);
        for (provider, model) in &changes.models {
            // A provider that only exists in the built-in defaults has no table to edit.
            let providers = table(root, "providers")?;
            set(table(providers, provider)?, "model", model.trim());
        }
        let assistant = table(root, "assistant")?;
        if let Some(name) = &changes.assistant_name {
            set(assistant, "name", name.trim());
        }
        change(assistant, "user_name", &changes.user_name);
        change(assistant, "persona", &changes.persona);

        let text = document.to_string();
        // Nothing is written unless what we're about to write loads.
        let settings = self.parse_file(&text)?;
        self.write(&text)?;
        Ok(settings)
    }

    async fn create_example(&self) -> Result<bool> {
        if self.exists() {
            return Ok(false);
        }
        self.write(EXAMPLE)?;
        Ok(true)
    }

    fn location(&self) -> String {
        self.path.display().to_string()
    }

    fn exists(&self) -> bool {
        self.path.exists()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use friday_domain::settings::ProviderSettings;

    use super::*;

    #[test]
    fn example_config_parses() {
        let settings = parse(EXAMPLE).unwrap();
        assert_eq!(settings.default_provider, "gemini");
        assert_eq!(settings.providers.len(), 4);
        assert!(matches!(
            settings.provider("ollama").unwrap(),
            ProviderSettings::OpenaiCompatible { reasoning_effort: Some(effort), .. } if effort == "none"
        ));
    }

    #[test]
    fn empty_config_defaults_to_gemini() {
        let settings = parse("").unwrap();
        assert_eq!(settings.default_provider, "gemini");
        assert_eq!(settings.provider("gemini").unwrap().model(), "gemini-helium");
        assert_eq!(
            settings.provider("claude").unwrap(),
            &ProviderSettings::Anthropic {
                model: "claude-opus-5-5".into(),
                effort: Some("medium".into()),
                fallbacks: true,
            }
        );
        assert_eq!(settings.assistant.name, "Friday");
    }

    #[test]
    fn unknown_default_provider_is_an_error() {
        assert!(parse("default_provider = \"nope\"").is_err());
        assert!(parse("private_provider = \"nope\"").is_err());
        let taken = parse("[integrations.moodle]\ncommand = \"x\"").unwrap_err();
        assert!(taken.to_string().contains("another name"), "{taken}");
    }

    #[tokio::test]
    async fn edits_keep_comments_and_refuse_bad_values() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TomlSettings {
            path: dir.path().join("friday.toml"),
        };
        assert!(settings.create_example().await.unwrap());
        assert!(!settings.create_example().await.unwrap());
        let changes = SettingsChanges {
            default_provider: Some("ollama".into()),
            models: BTreeMap::from([("ollama".into(), "qwen3:14b".into())]),
            private_provider: Change::Set("ollama".into()),
            user_name: Change::Clear,
            persona: Change::Set("Be brief.".into()),
            ..Default::default()
        };
        let saved = settings.edit(&changes).await.unwrap();
        assert_eq!(saved.default_provider, "ollama");
        assert_eq!(saved.provider("ollama").unwrap().model(), "qwen3:14b");
        assert_eq!(saved.private_provider.as_deref(), Some("ollama"));
        assert_eq!(saved.assistant.user_name, None);
        let text = std::fs::read_to_string(&settings.path).unwrap();
        assert!(text.contains("# Which entry under [providers] Friday talks to."));
        assert!(text.contains("# \"none\" turns off qwen3's silent thinking"));

        let bad = SettingsChanges {
            default_provider: Some("nope".into()),
            ..Default::default()
        };
        assert!(settings.edit(&bad).await.is_err());
        assert_eq!(std::fs::read_to_string(&settings.path).unwrap(), text);
    }

    #[tokio::test]
    async fn trailing_comments_survive_an_edit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("friday.toml");
        std::fs::write(&path, "default_provider = \"gemini\" # for now\n").unwrap();
        let settings = TomlSettings { path: path.clone() };
        let changes = SettingsChanges {
            default_provider: Some("claude".into()),
            ..Default::default()
        };
        settings.edit(&changes).await.unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("default_provider = \"claude\" # for now"), "{text}");
    }
}
