//! `friday.toml`: the settings file. Edits go through `toml_edit`, which keeps the user's
//! comments and layout.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use async_trait::async_trait;
use friday_domain::Change;
use friday_domain::backups::{BackupChanges, BackupSettings};
use friday_domain::devices::{RemoteChanges, RemoteSettings};
use friday_domain::settings::{PlannerChanges, PlannerSettings, Settings, SettingsChanges, SettingsRepository};
use toml_edit::{Array, DocumentMut, Item, Table, Value, value};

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

impl TomlSettings {
    /// Puts another file in the place of this one, such as from a backup.
    pub fn replace(&self, text: &str) -> Result<()> {
        self.parse_file(text)?;
        self.write(text)
    }
}

fn edit_backup(root: &mut Table, changes: &BackupChanges, now: &BackupSettings) -> Result<()> {
    if *changes == BackupChanges::default() {
        return Ok(());
    }
    let backup = table(root, "backup")?;
    if changes.nightly.is_some() {
        set(backup, "nightly", now.nightly);
    }
    if changes.keep.is_some() {
        set(backup, "keep", i64::from(now.keep));
    }
    if changes.folder.is_some() {
        let folder = now.folder.clone().map_or(Change::Clear, Change::Set);
        change(backup, "folder", &folder);
    }
    Ok(())
}

fn edit_remote(root: &mut Table, changes: &RemoteChanges, now: &RemoteSettings) -> Result<()> {
    if *changes == RemoteChanges::default() {
        return Ok(());
    }
    let remote = table(root, "remote")?;
    if changes.enabled.is_some() {
        set(remote, "enabled", now.enabled);
    }
    if changes.port.is_some() {
        set(remote, "port", i64::from(now.port));
    }
    if let (Some(_), Some(address)) = (&changes.address, &now.address) {
        set(remote, "address", address);
    }
    Ok(())
}

/// The same settings with remote access off. The rest of the file stays as it is.
pub fn without_remote_access(text: &str) -> Result<String> {
    if !parse(text)?.remote.enabled {
        return Ok(text.to_string());
    }
    let mut document: DocumentMut = text.parse()?;
    set(table(document.as_table_mut(), "remote")?, "enabled", false);
    Ok(document.to_string())
}

/// The same settings with the `[cloud]` of this computer, which is how it reaches the copy that they came from.
pub fn with_cloud_from(text: &str, here: &str) -> Result<String> {
    let (mut document, here): (DocumentMut, DocumentMut) = (text.parse()?, here.parse()?);
    match here.get("cloud") {
        Some(cloud) => document.insert("cloud", cloud.clone()),
        None => document.remove("cloud"),
    };
    Ok(document.to_string())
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
fn set(table: &mut Table, key: &str, to: impl Into<Value>) {
    let mut new = value(to);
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

/// Writes what changed. `now` has the days under the names Friday uses.
fn edit_planner(root: &mut Table, changes: &PlannerChanges, now: &PlannerSettings) -> Result<()> {
    if *changes == PlannerChanges::default() {
        return Ok(());
    }
    let planner = table(root, "planner")?;
    if changes.study_hours.is_some() {
        set(planner, "study_hours", now.study_hours.as_str());
    }
    for (key, changed, minutes) in [
        (
            "longest_block_minutes",
            changes.longest_block_minutes,
            now.longest_block_minutes,
        ),
        (
            "shortest_block_minutes",
            changes.shortest_block_minutes,
            now.shortest_block_minutes,
        ),
        ("break_minutes", changes.break_minutes, now.break_minutes),
        ("daily_minutes", changes.daily_minutes, now.daily_minutes),
        ("buffer_hours", changes.buffer_hours, now.buffer_hours),
    ] {
        if changed.is_some() {
            set(planner, key, i64::from(minutes));
        }
    }
    if changes.suggest.is_some() {
        set(planner, "suggest", now.suggest);
    }
    if !changes.days.is_empty() {
        let days = table(planner, "days")?;
        let gone: Vec<_> = days
            .iter()
            .map(|(day, _)| day.to_string())
            .filter(|day| !now.days.contains_key(day))
            .collect();
        for day in gone {
            days.remove(&day);
        }
        for (day, hours) in &now.days {
            set(days, day, hours.as_str());
        }
    }
    Ok(())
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
        let edited = self.parse_file(&text)?.edited(changes)?;

        let mut document: DocumentMut = text.parse().context("invalid config")?;
        let root = document.as_table_mut();
        if let Some(name) = &changes.default_provider {
            set(root, "default_provider", name);
        }
        change(root, "private_provider", &changes.private_provider);
        change(root, "offline_provider", &changes.offline_provider);
        for (provider, model) in &changes.models {
            // A provider that only exists in the built-in defaults has no table to edit.
            let providers = table(root, "providers")?;
            set(table(providers, provider)?, "model", model.trim());
        }
        for provider in changes.fallback_models.keys() {
            let models = edited.provider(provider)?.fallback_models().unwrap_or_default();
            let providers = table(root, "providers")?;
            let models: Array = models.iter().map(String::as_str).collect();
            set(table(providers, provider)?, "fallback_models", models);
        }
        let assistant = table(root, "assistant")?;
        if let Some(name) = &changes.assistant_name {
            set(assistant, "name", name.trim());
        }
        change(assistant, "user_name", &changes.user_name);
        change(assistant, "persona", &changes.persona);
        edit_planner(root, &changes.planner, &edited.planner)?;
        edit_backup(root, &changes.backup, &edited.backup)?;
        edit_remote(root, &changes.remote, &edited.remote)?;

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

    use friday_domain::settings::{PlannerChanges, ProviderSettings};

    use super::*;

    #[test]
    fn example_config_parses() {
        let settings = parse(EXAMPLE).unwrap();
        assert_eq!(settings.default_provider, "gemini");
        assert_eq!(settings.providers.len(), 4);
        // The same as without a file.
        assert_eq!(
            settings.provider("gemini").unwrap(),
            Settings::default().provider("gemini").unwrap()
        );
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
            fallback_models: BTreeMap::from([("gemini".into(), vec!["x".into(), " y".into()])]),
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
        assert!(text.contains("fallback_models = [\"x\", \"y\"]"), "{text}");
        assert!(text.contains("# \"none\" turns off qwen3's silent thinking"));

        let bad = SettingsChanges {
            default_provider: Some("nope".into()),
            ..Default::default()
        };
        assert!(settings.edit(&bad).await.is_err());
        assert_eq!(std::fs::read_to_string(&settings.path).unwrap(), text);
    }

    #[tokio::test]
    async fn planning_preferences_are_edited_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TomlSettings {
            path: dir.path().join("friday.toml"),
        };
        settings.create_example().await.unwrap();
        let edit = async |planner: PlannerChanges| {
            let changes = SettingsChanges {
                planner,
                ..Default::default()
            };
            settings.edit(&changes).await.map(|saved| saved.planner)
        };
        let day = |hours: &str| PlannerChanges {
            days: BTreeMap::from([("Sunday".into(), hours.into())]),
            ..Default::default()
        };
        let saved = edit(PlannerChanges {
            study_hours: Some("16:00-22:00".into()),
            daily_minutes: Some(240),
            ..day("off")
        });
        let saved = saved.await.unwrap();
        assert_eq!((saved.study_hours.as_str(), saved.daily_minutes), ("16:00-22:00", 240));
        assert_eq!(saved.days, BTreeMap::from([("sun".into(), "off".into())]));
        let text = std::fs::read_to_string(&settings.path).unwrap();
        assert!(
            text.contains("# Most work to plan in one day.\ndaily_minutes = 240"),
            "{text}"
        );
        assert!(edit(day("")).await.unwrap().days.is_empty());
        assert!(edit(day("late")).await.is_err());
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
