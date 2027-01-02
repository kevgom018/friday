//! The model on this computer that stands in while the usual one can't be reached
//! (docs/decisions/0049-a-local-model-without-internet.md). What it gets may be private, so before each request
//! Ollama is asked whether the model really runs here: it offers models of its own cloud under the same
//! address.

use std::time::Duration;

use anyhow::{Result, bail};
use async_trait::async_trait;
use friday_application::ports::{ChatRequest, ChatResponse, KeySource, OnText, Provider};
use friday_domain::models::{NotReached, UsedUp};
use serde::Deserialize;
use serde_json::json;

use super::openai_compat::OpenAiCompatProvider;

/// It only looks something up in its own files.
const PATIENCE: Duration = Duration::from_secs(5);

pub struct LocalModel {
    model: OpenAiCompatProvider,
    /// Ollama's own API, beside the one that others have too.
    show: String,
    http: reqwest::Client,
}

/// What Ollama says about a model. Other servers don't have this.
#[derive(Deserialize)]
struct Shown {
    #[serde(default)]
    remote_host: String,
    #[serde(default)]
    remote_model: String,
    capabilities: Option<Vec<String>>,
}

impl LocalModel {
    pub fn new(model: OpenAiCompatProvider, base_url: &str) -> Result<Self> {
        let root = base_url.trim_end_matches('/');
        let root = root.strip_suffix("/v1").unwrap_or(root);
        Ok(Self {
            model,
            show: format!("{root}/api/show"),
            http: super::on_this_computer(reqwest::Client::builder())
                .timeout(PATIENCE)
                .build()?,
        })
    }

    async fn check(&self, needs_tools: bool) -> Result<()> {
        let model = self.model.model();
        let asked = self.http.post(&self.show).json(&json!({ "model": model })).send().await;
        let answer = match asked {
            Ok(answer) => answer,
            Err(err) if err.is_connect() => bail!(NotReached(format!("nothing answers at {}", self.show))),
            Err(_) => bail!("the server of `{model}` didn't say what it is"),
        };
        // Not Ollama, or a model that it doesn't have. Then the request itself says so.
        if !answer.status().is_success() {
            return Ok(());
        }
        let Ok(shown) = answer.json::<Shown>().await else {
            return Ok(());
        };
        if !shown.remote_host.is_empty() || !shown.remote_model.is_empty() {
            bail!("it runs in Ollama's cloud, not on this computer, so nothing was sent to it; choose another model");
        }
        let has_tools = shown
            .capabilities
            .is_none_or(|all| all.iter().any(|capability| capability == "tools"));
        if needs_tools && !has_tools {
            bail!("it can't use tools, which Friday needs to look things up; choose a model that can");
        }
        Ok(())
    }
}

#[async_trait]
impl Provider for LocalModel {
    fn name(&self) -> &str {
        self.model.name()
    }

    fn model(&self) -> String {
        self.model.model()
    }

    // It may be the usual provider, too.
    fn used_up(&self) -> Vec<UsedUp> {
        self.model.used_up()
    }

    fn key_source(&self) -> KeySource {
        self.model.key_source()
    }

    async fn chat(&self, request: ChatRequest<'_>) -> Result<ChatResponse> {
        self.check(!request.tools.is_empty()).await?;
        self.model.chat(request).await
    }

    async fn chat_streaming(&self, request: ChatRequest<'_>, on_text: OnText<'_>) -> Result<ChatResponse> {
        self.check(!request.tools.is_empty()).await?;
        self.model.chat_streaming(request, on_text).await
    }
}
