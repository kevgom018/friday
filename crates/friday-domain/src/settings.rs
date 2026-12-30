//! **Settings**: which model Friday uses and how she behaves. The user owns them, in
//! `friday.toml`. Keys are never part of the settings: they're credentials, kept in the OS
//! keychain (docs/decisions/0005-secrets-in-os-keychain.md).

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::shared::Change;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// Key into `providers`.
    #[serde(default = "default_provider_name")]
    pub default_provider: String,
    #[serde(default)]
    pub assistant: AssistantSettings,
    #[serde(default = "default_providers")]
    pub providers: BTreeMap<String, ProviderSettings>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantSettings {
    pub name: String,
    pub user_name: Option<String>,
    pub persona: Option<String>,
    pub max_tokens: u32,
    pub max_steps: usize,
    pub history_messages: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderSettings {
    /// Claude through the official Anthropic SDK.
    Anthropic {
        #[serde(default = "default_claude_model")]
        model: String,
        /// `low` | `medium` | `high` | `xhigh` | `max`; `None` uses the API default.
        #[serde(default = "default_effort")]
        effort: Option<String>,
        /// Server-side refusal fallbacks.
        #[serde(default = "yes")]
        fallbacks: bool,
    },
    /// Anything that speaks the OpenAI chat-completions API: Ollama, vLLM, OpenAI, LM Studio...
    OpenaiCompatible {
        base_url: String,
        model: String,
        #[serde(default)]
        api_key_env: Option<String>,
        /// Sent as `reasoning_effort`. `"none"` turns off thinking on models such as qwen3,
        /// which otherwise think silently for a long time before answering.
        #[serde(default)]
        reasoning_effort: Option<String>,
    },
}

impl Default for AssistantSettings {
    fn default() -> Self {
        Self {
            name: "Friday".into(),
            user_name: None,
            persona: None,
            max_tokens: 16_000,
            max_steps: 12,
            history_messages: 200,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_provider: default_provider_name(),
            assistant: AssistantSettings::default(),
            providers: default_providers(),
        }
    }
}

impl Settings {
    pub fn provider(&self, name: &str) -> Result<&ProviderSettings> {
        match self.providers.get(name) {
            Some(provider) => Ok(provider),
            None => bail!(
                "no provider named `{name}` (configured: {})",
                self.providers.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

impl ProviderSettings {
    pub fn model(&self) -> &str {
        match self {
            Self::Anthropic { model, .. } | Self::OpenaiCompatible { model, .. } => model,
        }
    }

    /// Whether it can't work without a key. Local servers usually can; one whose settings
    /// name a variable for the key can't. Claude reports missing credentials itself.
    pub fn expects_key(&self) -> bool {
        matches!(
            self,
            Self::OpenaiCompatible {
                api_key_env: Some(_),
                ..
            }
        )
    }
}

fn default_provider_name() -> String {
    "gemini".into()
}

fn default_claude_model() -> String {
    "claude-opus-5-5".into()
}

fn default_effort() -> Option<String> {
    Some("medium".into())
}

fn yes() -> bool {
    true
}

fn default_providers() -> BTreeMap<String, ProviderSettings> {
    BTreeMap::from([
        (
            "gemini".into(),
            ProviderSettings::OpenaiCompatible {
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                model: "gemini-helium".into(),
                api_key_env: Some("GEMINI_API_KEY".into()),
                reasoning_effort: None,
            },
        ),
        (
            "claude".into(),
            ProviderSettings::Anthropic {
                model: default_claude_model(),
                effort: default_effort(),
                fallbacks: true,
            },
        ),
    ])
}

/// An edit from a client. A provider's address is deliberately not here: changing it could
/// send the user's key to another server, so that takes editing the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SettingsChanges {
    pub default_provider: Option<String>,
    /// New models, by provider.
    pub models: BTreeMap<String, String>,
    pub assistant_name: Option<String>,
    pub user_name: Change<String>,
    pub persona: Change<String>,
}

impl Settings {
    /// Applies an edit, or explains what's wrong with it and changes nothing.
    pub fn edited(&self, changes: &SettingsChanges) -> Result<Self> {
        let mut settings = self.clone();
        for (provider, model) in &changes.models {
            let model = model.trim();
            if model.is_empty() {
                bail!("the model for `{provider}` is empty");
            }
            self.provider(provider)?;
            if let Some(ProviderSettings::Anthropic { model: current, .. })
            | Some(ProviderSettings::OpenaiCompatible { model: current, .. }) = settings.providers.get_mut(provider)
            {
                *current = model.to_string();
            }
        }
        if let Some(name) = &changes.default_provider {
            self.provider(name)?;
            settings.default_provider = name.clone();
        }
        if let Some(name) = &changes.assistant_name {
            if name.trim().is_empty() {
                bail!("the assistant needs a name");
            }
            settings.assistant.name = name.trim().to_string();
        }
        changes.user_name.clone().apply(&mut settings.assistant.user_name);
        changes.persona.clone().apply(&mut settings.assistant.persona);
        Ok(settings)
    }
}

/// Where the settings are kept, such as `friday.toml`.
#[async_trait]
pub trait SettingsRepository: Send + Sync {
    /// Missing settings give the defaults.
    async fn load(&self) -> Result<Settings>;
    /// Saves an edit, keeping everything else the user wrote (comments included).
    async fn edit(&self, changes: &SettingsChanges) -> Result<Settings>;
    /// Writes an annotated example unless settings exist. Returns whether it did.
    async fn create_example(&self) -> Result<bool>;
    /// Where they are, for the user.
    fn location(&self) -> String;
    fn exists(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_are_checked_as_a_whole() {
        let settings = Settings::default();
        let edited = settings
            .edited(&SettingsChanges {
                default_provider: Some("claude".into()),
                models: BTreeMap::from([("claude".into(), " claude-x ".into())]),
                user_name: Change::Set("boss".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(edited.default_provider, "claude");
        assert_eq!(edited.provider("claude").unwrap().model(), "claude-x");
        assert_eq!(edited.assistant.user_name.as_deref(), Some("boss"));
        for bad in [
            SettingsChanges {
                default_provider: Some("nope".into()),
                ..Default::default()
            },
            SettingsChanges {
                models: BTreeMap::from([("nope".into(), "x".into())]),
                ..Default::default()
            },
            SettingsChanges {
                assistant_name: Some(" ".into()),
                ..Default::default()
            },
        ] {
            assert!(settings.edited(&bad).is_err());
        }
    }
}
