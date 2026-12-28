//! `friday.toml`: which model to use and how Friday behaves.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Key into `providers`.
    #[serde(default = "default_provider_name")]
    pub default_provider: String,
    #[serde(default)]
    pub assistant: AssistantConfig,
    #[serde(default = "default_providers")]
    pub providers: BTreeMap<String, ProviderConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AssistantConfig {
    pub name: String,
    pub user_name: Option<String>,
    pub persona: Option<String>,
    pub max_tokens: u32,
    pub max_steps: usize,
    pub history_messages: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderConfig {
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

impl Default for AssistantConfig {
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

impl Default for Config {
    fn default() -> Self {
        Self {
            default_provider: default_provider_name(),
            assistant: AssistantConfig::default(),
            providers: default_providers(),
        }
    }
}

impl Config {
    /// Loads the config from `path`, else `$FRIDAY_CONFIG`, else the standard location.
    /// A missing file gives the defaults (Gemini, with Claude also configured). Returns the path it looked at too.
    pub fn load(path: Option<&Path>) -> Result<(Self, PathBuf)> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => match std::env::var_os("FRIDAY_CONFIG") {
                Some(path) => PathBuf::from(path),
                None => paths::config_file()?,
            },
        };
        let config = if path.exists() {
            let text = std::fs::read_to_string(&path).with_context(|| format!("could not read {}", path.display()))?;
            Self::parse(&text).with_context(|| format!("invalid config in {}", path.display()))?
        } else {
            Self::default()
        };
        Ok((config, path))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text)?;
        config.provider(&config.default_provider)?;
        Ok(config)
    }

    pub fn provider(&self, name: &str) -> Result<&ProviderConfig> {
        match self.providers.get(name) {
            Some(provider) => Ok(provider),
            None => bail!(
                "no provider named `{name}` (configured: {})",
                self.providers.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
        }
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

fn default_providers() -> BTreeMap<String, ProviderConfig> {
    BTreeMap::from([
        (
            "gemini".into(),
            ProviderConfig::OpenaiCompatible {
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
                model: "gemini-helium".into(),
                api_key_env: Some("GEMINI_API_KEY".into()),
                reasoning_effort: None,
            },
        ),
        (
            "claude".into(),
            ProviderConfig::Anthropic {
                model: default_claude_model(),
                effort: default_effort(),
                fallbacks: true,
            },
        ),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let config = Config::parse(include_str!("../../../friday.example.toml")).unwrap();
        assert_eq!(config.default_provider, "gemini");
        assert_eq!(config.providers.len(), 4);
        assert!(matches!(
            config.provider("ollama").unwrap(),
            ProviderConfig::OpenaiCompatible { reasoning_effort: Some(effort), .. } if effort == "none"
        ));
    }

    #[test]
    fn empty_config_defaults_to_gemini() {
        let config = Config::parse("").unwrap();
        assert_eq!(config.default_provider, "gemini");
        assert!(matches!(
            config.provider("gemini").unwrap(),
            ProviderConfig::OpenaiCompatible { model, .. } if model == "gemini-helium"
        ));
        assert_eq!(
            config.provider("claude").unwrap(),
            &ProviderConfig::Anthropic {
                model: "claude-opus-5-5".into(),
                effort: Some("medium".into()),
                fallbacks: true,
            }
        );
        assert_eq!(config.assistant.name, "Friday");
    }

    #[test]
    fn unknown_default_provider_is_an_error() {
        assert!(Config::parse("default_provider = \"nope\"").is_err());
    }
}
