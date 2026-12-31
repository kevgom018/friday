//! Adapters for real language models. Each converts Friday's own messages to a provider's
//! wire format, so a conversation can switch models (docs/decisions/0003).

pub mod claude;
pub mod openai_compat;

use std::sync::Arc;

use anyhow::Result;
use friday_application::ports::{Provider, SecretStore};
use friday_domain::models::Lineup;
use friday_domain::settings::ProviderSettings;

/// Reads the provider's key, so it can block while macOS asks the user to allow that.
pub fn build_provider(name: &str, settings: &ProviderSettings, secrets: &dyn SecretStore) -> Result<Arc<dyn Provider>> {
    Ok(match settings {
        ProviderSettings::Anthropic {
            model,
            effort,
            fallbacks,
        } => Arc::new(claude::ClaudeProvider::new(
            name,
            model,
            effort.clone(),
            *fallbacks,
            secrets,
        )?),
        ProviderSettings::OpenaiCompatible {
            base_url,
            model,
            fallback_models,
            api_key_env,
            reasoning_effort,
        } => Arc::new(openai_compat::OpenAiCompatProvider::new(
            name,
            base_url,
            Lineup::new(model, fallback_models),
            api_key_env.as_deref(),
            reasoning_effort.clone(),
            secrets,
        )?),
    })
}

/// A tool in the shape the Claude Messages API uses.
#[derive(serde::Serialize)]
struct ToolWire<'a> {
    name: &'a str,
    description: &'a str,
    input_schema: &'a serde_json::Value,
}
