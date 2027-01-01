//! Requests to a service's API. All of them read: there's nothing here that sends anything but
//! `GET`.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use friday_domain::integrations::Account;
use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::how_to_sign_in;
use crate::llm::CONNECT;

const PATIENCE: Duration = Duration::from_secs(30);
const LARGEST_ANSWER: usize = 30 * 1024 * 1024;

/// What a service means by a refusal of its own, from the `error` it sent. `None` if it's one of
/// the usual ones.
pub type Explain = fn(StatusCode, &Value) -> Option<anyhow::Error>;

pub struct Api {
    account: Account,
    /// What the user calls the service.
    name: &'static str,
    http: reqwest::Client,
    token: String,
    explain: Explain,
}

/// It isn't there, or it isn't the user's to read.
#[derive(Debug)]
pub struct NotThere(&'static str);

impl std::fmt::Display for NotThere {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} doesn't have that, or doesn't let you see it", self.0)
    }
}

impl std::error::Error for NotThere {}

impl Api {
    /// `headers` go with every request.
    pub fn new(
        account: Account,
        name: &'static str,
        token: String,
        headers: &[(HeaderName, &'static str)],
        explain: Explain,
    ) -> Result<Self> {
        let headers: HeaderMap = headers
            .iter()
            .map(|(name, value)| (name.clone(), HeaderValue::from_static(value)))
            .collect();
        let http = http().default_headers(headers).redirect(Policy::none()).build()?;
        Ok(Self {
            account,
            name,
            http,
            token,
            explain,
        })
    }

    pub async fn get<T: DeserializeOwned>(&self, address: &str, query: &[(&str, &str)]) -> Result<T> {
        // Following a redirect could send the token somewhere else, so none is.
        let request = self.http.get(address).query(query).bearer_auth(&self.token);
        let (status, body) = answer(request, self.name, LARGEST_ANSWER).await?;
        if !status.is_success() {
            return Err(self.refusal(status, &body));
        }
        // Serde's messages can quote what it read.
        serde_json::from_slice(&body)
            .ok()
            .with_context(|| format!("{}'s answer broke off, or wasn't what Friday expected", self.name))
    }

    fn refusal(&self, status: StatusCode, body: &[u8]) -> anyhow::Error {
        let error = serde_json::from_slice::<Value>(body).unwrap_or_default()["error"].take();
        let name = self.name;
        if let Some(explained) = (self.explain)(status, &error) {
            return explained;
        }
        match status {
            StatusCode::UNAUTHORIZED => {
                let sign_in = how_to_sign_in(self.account);
                anyhow!("{name} doesn't accept Friday's sign-in any more; {sign_in}")
            }
            StatusCode::NOT_FOUND | StatusCode::GONE | StatusCode::FORBIDDEN => anyhow!(NotThere(name)),
            StatusCode::TOO_MANY_REQUESTS => too_often(name),
            status if status.is_server_error() => {
                anyhow!("{name} isn't working right now ({status}); Friday will try again later")
            }
            status => anyhow!("{name} refused the request ({status})"),
        }
    }
}

pub fn too_often(name: &str) -> anyhow::Error {
    anyhow!("{name} says Friday asked too often; she'll try again later")
}

pub fn http() -> reqwest::ClientBuilder {
    let version = concat!("Friday/", env!("CARGO_PKG_VERSION"));
    reqwest::Client::builder()
        .connect_timeout(CONNECT)
        .timeout(PATIENCE)
        .user_agent(version)
}

/// The status and the whole body. One that breaks off is an error: what's missing from it would
/// look removed.
pub async fn answer(request: reqwest::RequestBuilder, name: &str, largest: usize) -> Result<(StatusCode, Vec<u8>)> {
    // Reqwest's errors quote the address, which can have what was searched for, or a secret.
    let problem = |err: reqwest::Error| match err.is_timeout() && !err.is_connect() {
        true => anyhow!("{name} didn't answer in time; Friday will try again later"),
        false => anyhow!("Friday couldn't reach {name}; check the internet connection"),
    };
    let mut response = request.send().await.map_err(problem)?;
    let status = response.status();
    let mut body = Vec::new();
    while let Some(piece) = response.chunk().await.map_err(problem)? {
        body.extend_from_slice(&piece);
        if body.len() > largest {
            bail!("{name}'s answer was too long");
        }
    }
    Ok((status, body))
}
