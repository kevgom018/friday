//! Tavily, a search service (<https://docs.tavily.com/documentation/api-reference/endpoint/search>).

use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_application::ports::{KeySource, SecretStore, WebSearch};
use friday_domain::settings::SearchSettings;
use friday_domain::web::{SearchQuery, SearchResult, WebAddress};
use reqwest::redirect::Policy;
use serde::Deserialize;
use serde_json::json;

use super::read_at_most;
use crate::llm::CONNECT;
use crate::secrets::find_key;

const RESULTS: usize = 6;
const LARGEST_ANSWER: usize = 2 * 1024 * 1024;

pub struct Tavily {
    http: reqwest::Client,
    endpoint: String,
    key: Option<String>,
    key_source: KeySource,
}

#[derive(Deserialize)]
struct Answer {
    results: Vec<Found>,
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    title: Option<String>,
    url: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    published_date: Option<String>,
}

impl Tavily {
    /// Reads the key, so it can block while macOS asks the user to allow that. Without one it
    /// still exists, and says how to add it when it's used.
    pub fn new(settings: &SearchSettings, secrets: &dyn SecretStore) -> Result<Self> {
        let (key, key_source) = find_key(settings.kind.account(), settings.api_key_env.as_deref(), secrets);
        Ok(Self {
            http: reqwest::Client::builder()
                .connect_timeout(CONNECT)
                .timeout(Duration::from_secs(30))
                // The key goes to this address and nowhere else.
                .redirect(Policy::none())
                .build()?,
            endpoint: format!("{}/search", settings.base_url.trim_end_matches('/')),
            key,
            key_source,
        })
    }

    pub fn key_source(&self) -> KeySource {
        self.key_source
    }
}

#[async_trait]
impl WebSearch for Tavily {
    fn name(&self) -> &str {
        "Tavily"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<SearchResult>> {
        let Some(key) = &self.key else {
            bail!(
                "web search needs a Tavily key. It's free at https://app.tavily.com; save it with \
                 `friday auth set tavily`, or in the app under Settings → Keys"
            );
        };
        let mut body = json!({
            "query": query.text(),
            "search_depth": "basic", // one credit; the others can cost two
            "topic": if query.news { "news" } else { "general" },
            "max_results": RESULTS,
            "include_published_date": true,
        });
        if let Some(within) = query.within {
            body["time_range"] = json!(within.as_str());
        }
        let sent = self.http.post(&self.endpoint).bearer_auth(key).json(&body).send().await;
        // Not the error itself: it isn't useful to the user.
        let Ok(response) = sent else {
            bail!("could not reach Tavily; the internet connection may be down");
        };
        match response.status().as_u16() {
            200 => {}
            401 | 403 => bail!("Tavily doesn't accept the saved key; save another with `friday auth set tavily`"),
            429 => bail!("Tavily is getting too many searches; try again in a minute"),
            432 | 433 => bail!("this month's free Tavily searches are used up; app.tavily.com says when they renew"),
            other => bail!("Tavily answered with an error ({other}); try again later"),
        }
        let (answer, _) = read_at_most(response, LARGEST_ANSWER).await?;
        let answer: Answer = serde_json::from_slice(&answer).context("Tavily's answer makes no sense")?;
        Ok(answer
            .results
            .into_iter()
            .filter_map(|found| {
                Some(SearchResult {
                    address: WebAddress::parse(&found.url).ok()?,
                    title: found.title.unwrap_or_default(),
                    excerpt: found.content.unwrap_or_default(),
                    published: found.published_date,
                })
            })
            .collect())
    }
}
