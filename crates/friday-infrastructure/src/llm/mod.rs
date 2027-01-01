//! Adapters for real language models. Each converts Friday's own messages to a provider's
//! wire format, so a conversation can switch models (docs/decisions/0003).

pub mod claude;
pub mod local;
pub mod openai_compat;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use friday_application::ports::{Provider, SecretStore};
use friday_domain::models::Lineup;
use friday_domain::settings::ProviderSettings;

/// A server that's there answers long before this. Without internet, nobody wants to wait.
pub(crate) const CONNECT: Duration = Duration::from_secs(5);

/// For a server on this computer: what's sent to it may be private, so it goes neither through a proxy nor
/// where a redirect leads.
fn on_this_computer(client: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    client.no_proxy().redirect(reqwest::redirect::Policy::none())
}

/// The one that stands in while the usual one can't be reached. The settings have checked that it's here.
pub fn build_local(name: &str, settings: &ProviderSettings, secrets: &dyn SecretStore) -> Result<Arc<dyn Provider>> {
    let ProviderSettings::OpenaiCompatible { base_url, .. } = settings else {
        bail!("`{name}` isn't on this computer");
    };
    let model = compatible(name, settings, secrets)?;
    Ok(Arc::new(local::LocalModel::new(model, base_url)?))
}

fn compatible(
    name: &str,
    settings: &ProviderSettings,
    secrets: &dyn SecretStore,
) -> Result<openai_compat::OpenAiCompatProvider> {
    let ProviderSettings::OpenaiCompatible {
        base_url,
        model,
        fallback_models,
        api_key_env,
        reasoning_effort,
    } = settings
    else {
        bail!("`{name}` doesn't speak the OpenAI API");
    };
    openai_compat::OpenAiCompatProvider::new(
        name,
        base_url,
        settings.is_here(),
        Lineup::new(model, fallback_models),
        api_key_env.as_deref(),
        reasoning_effort.clone(),
        secrets,
    )
}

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
        ProviderSettings::OpenaiCompatible { .. } => Arc::new(compatible(name, settings, secrets)?),
    })
}

/// A tool in the shape the Claude Messages API uses.
#[derive(serde::Serialize)]
struct ToolWire<'a> {
    name: &'a str,
    description: &'a str,
    input_schema: &'a serde_json::Value,
}
