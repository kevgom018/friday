//! Signing in with OAuth, the way programs on a computer do it (RFC 8252): the user agrees in
//! their browser, on the service's own page, and the browser brings the answer back to an address
//! on this computer that only exists for that. Friday never sees a password.
//!
//! What's kept, in the OS keychain, is a refresh token. The servers only ever get access tokens,
//! which last about an hour.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use friday_application::ports::SecretStore;
use oauth2::basic::{BasicClient, BasicErrorResponseType, BasicTokenResponse};
use oauth2::{
    AsyncHttpClient, AuthType, AuthUrl, AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointNotSet,
    EndpointSet, HttpRequest, HttpResponse, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, RefreshToken,
    RequestTokenError, Scope, TokenResponse, TokenUrl,
};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::timeout;
use url::Url;

use super::{Purpose, how_to_sign_in};
use crate::llm::CONNECT;

const PATIENCE: Duration = Duration::from_secs(30);
/// How long the user has to agree in the browser.
const TIME_TO_SIGN_IN: Duration = Duration::from_secs(10 * 60);
const LARGEST_ANSWER: usize = 1024 * 1024;

/// Where to sign in, and what to ask for.
#[derive(Debug, Clone)]
pub struct Service {
    pub purpose: Purpose,
    /// What the user calls it.
    pub name: &'static str,
    pub sign_in: String,
    pub token: String,
    /// What the service calls this computer when the browser comes back: `127.0.0.1`, unless it
    /// only takes `localhost`.
    pub comes_back_to: &'static str,
    pub scopes: &'static [&'static str],
    /// What this service wants to hear besides what the standard says.
    pub extra: &'static [(&'static str, &'static str)],
    /// What a refusal may mean here, and what to do then.
    pub if_refused: Option<&'static str>,
}

/// The program that asks, as the service knows it. The user registers it themselves, so nobody
/// else's program stands between them and their account.
#[derive(Clone, Serialize, Deserialize)]
pub struct OAuthClient {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

impl OAuthClient {
    pub fn new(id: &str, secret: Option<&str>) -> Result<Self> {
        let id = id.trim();
        if id.is_empty() || id.contains(char::is_whitespace) {
            bail!("that isn't a client ID; copy it from the page where you created the client");
        }
        let secret = secret.map(str::trim).filter(|secret| !secret.is_empty());
        Ok(Self {
            id: id.to_string(),
            secret: secret.map(str::to_string),
        })
    }

    /// The one the user gave before, so that signing in again doesn't take looking it up.
    pub fn saved(secrets: &dyn SecretStore, purpose: impl Into<Purpose>) -> Option<Self> {
        let saved = secrets.get_or_none(&Self::key(purpose.into()))?;
        serde_json::from_str(&saved).ok()
    }

    pub fn save(&self, secrets: &dyn SecretStore, purpose: impl Into<Purpose>) -> Result<()> {
        secrets.set(&Self::key(purpose.into()), &serde_json::to_string(self)?)
    }

    fn key(purpose: Purpose) -> String {
        format!("{purpose}-client")
    }
}

/// What the keychain holds for a sign-in.
#[derive(Clone, Serialize, Deserialize)]
pub struct SavedSignIn {
    pub client: OAuthClient,
    pub refresh_token: String,
}

impl SavedSignIn {
    pub fn parse(text: &str, purpose: impl Into<Purpose>) -> Result<Self> {
        // Serde's message could quote it.
        serde_json::from_str(text).map_err(|_| anyhow!("the saved sign-in makes no sense; {}", how_to_sign_in(purpose)))
    }

    pub fn save(&self, secrets: &dyn SecretStore, purpose: impl Into<Purpose>) -> Result<()> {
        secrets.set(purpose.into().as_str(), &serde_json::to_string(self)?)
    }
}

/// Lets a server read for a while.
pub struct Access {
    pub token: String,
    pub expires: DateTime<Utc>,
    /// Some services replace the refresh token now and then.
    pub new_refresh_token: Option<String>,
}

type Client = BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

fn client(service: &Service, client: &OAuthClient) -> Result<Client> {
    let mut built = BasicClient::new(ClientId::new(client.id.clone()));
    if let Some(secret) = &client.secret {
        built = built.set_client_secret(ClientSecret::new(secret.clone()));
    }
    Ok(built
        .set_auth_type(AuthType::RequestBody)
        .set_auth_uri(AuthUrl::new(service.sign_in.clone())?)
        .set_token_uri(TokenUrl::new(service.token.clone())?))
}

/// Trades the refresh token for one that lasts about an hour.
pub async fn access(service: &Service, saved: &SavedSignIn) -> Result<Access> {
    let refresh = RefreshToken::new(saved.refresh_token.clone());
    let asked = Utc::now();
    let answer = client(service, &saved.client)?
        .exchange_refresh_token(&refresh)
        .request_async(&Http::new()?)
        .await
        .map_err(|err| problem(service, err))?;
    let lasts = answer.expires_in().unwrap_or(Duration::from_secs(3600));
    let new = answer.refresh_token().map(|token| token.secret().clone());
    Ok(Access {
        token: answer.access_token().secret().clone(),
        expires: asked + lasts,
        new_refresh_token: new.filter(|new| *new != saved.refresh_token),
    })
}

/// The service's own words can hold anything, so only its error code is looked at.
fn problem(service: &Service, err: RequestTokenError<HttpProblem, oauth2::basic::BasicErrorResponse>) -> anyhow::Error {
    let name = service.name;
    match err {
        RequestTokenError::Request(HttpProblem(problem)) => anyhow!("{name} {problem}"),
        RequestTokenError::ServerResponse(answer) => match answer.error() {
            BasicErrorResponseType::InvalidGrant => anyhow!(
                "{name} doesn't accept Friday's sign-in any more; {}",
                how_to_sign_in(service.purpose)
            ),
            BasicErrorResponseType::InvalidClient | BasicErrorResponseType::UnauthorizedClient => {
                anyhow!(
                    "{name} doesn't know that client; check its ID, and its secret if it has one, and sign in again"
                )
            }
            _ => anyhow!("{name} refused the sign-in; {}", how_to_sign_in(service.purpose)),
        },
        _ => anyhow!("{name}'s answer to the sign-in made no sense"),
    }
}

/// A sign-in under way: waiting for the user to agree in the browser.
pub struct SignIn {
    service: Service,
    client: OAuthClient,
    listener: TcpListener,
    redirect: RedirectUrl,
    address: Url,
    /// Comes back with the answer, so that nobody else's is accepted.
    state: CsrfToken,
    /// Proves, when trading the code for a token, that it's us who asked for it (PKCE).
    verifier: PkceCodeVerifier,
}

impl SignIn {
    pub async fn begin(service: Service, client_: OAuthClient) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await;
        let listener = listener.context("couldn't listen for the browser's answer")?;
        let redirect = RedirectUrl::new(format!(
            "http://{}:{}",
            service.comes_back_to,
            listener.local_addr()?.port()
        ))?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let asking = client(&service, &client_)?.set_redirect_uri(redirect.clone());
        let mut asking = asking
            .authorize_url(CsrfToken::new_random)
            .set_pkce_challenge(challenge)
            .add_scopes(service.scopes.iter().map(|scope| Scope::new(scope.to_string())));
        for (name, value) in service.extra {
            asking = asking.add_extra_param(*name, *value);
        }
        let (address, state) = asking.url();
        Ok(Self {
            service,
            client: client_,
            listener,
            redirect,
            address,
            state,
            verifier,
        })
    }

    /// The page to open in the browser.
    pub fn address(&self) -> &str {
        self.address.as_str()
    }

    /// Waits for the user to agree.
    pub async fn finish(self) -> Result<SavedSignIn> {
        let name = self.service.name;
        let answer = timeout(
            TIME_TO_SIGN_IN,
            answer(&self.listener, &self.service, self.state.secret()),
        )
        .await;
        let code = answer.map_err(|_| anyhow!("the sign-in took too long; try again"))??;
        let tokens: BasicTokenResponse = client(&self.service, &self.client)?
            .set_redirect_uri(self.redirect)
            .exchange_code(AuthorizationCode::new(code))
            .set_pkce_verifier(self.verifier)
            .request_async(&Http::new()?)
            .await
            .map_err(|err| problem(&self.service, err))?;
        // The user can untick each one.
        let is_missing = |wanted: &str| {
            // It's what lets Friday stay signed in; services don't list it.
            let is_listed = wanted != "offline_access";
            // Microsoft may put the address of what they're for in front.
            let short = |scope: &str| scope.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
            let same = |scope: &Scope| short(scope) == short(wanted);
            is_listed && tokens.scopes().is_some_and(|granted| !granted.iter().any(same))
        };
        if self.service.scopes.iter().any(|scope| is_missing(scope)) {
            bail!("{name} says you didn't allow everything Friday needs; sign in again and tick every box");
        }
        let Some(refresh) = tokens.refresh_token() else {
            bail!("{name} didn't let Friday stay signed in; sign in again");
        };
        Ok(SavedSignIn {
            client: self.client,
            refresh_token: refresh.secret().clone(),
        })
    }
}

/// Listens until the browser comes with an answer to this sign-in. Browsers also open
/// connections they don't use, so each is looked at on its own.
async fn answer(listener: &TcpListener, service: &Service, state: &str) -> Result<String> {
    let (send, mut receive) = mpsc::channel(1);
    loop {
        tokio::select! {
            Some(answer) = receive.recv() => return answer,
            accepted = listener.accept() => {
                let (stream, _) = accepted.context("couldn't listen for the browser's answer")?;
                let (send, service, state) = (send.clone(), service.clone(), state.to_string());
                tokio::spawn(async move {
                    if let Ok(Some(answer)) = timeout(PATIENCE, one_answer(stream, &service, &state)).await {
                        let _ = send.send(answer).await;
                    }
                });
            }
        }
    }
}

/// `None` if it was about something else.
async fn one_answer(mut stream: TcpStream, service: &Service, state: &str) -> Option<Result<String>> {
    let mut request = Vec::new();
    while !request.windows(4).any(|end| end == b"\r\n\r\n") {
        let mut piece = [0; 2048];
        let read = stream.read(&mut piece).await.ok()?;
        if read == 0 || request.len() > 16 * 1024 {
            return None;
        }
        request.extend_from_slice(&piece[..read]);
    }
    let request = String::from_utf8(request).ok()?;
    let path = request.strip_prefix("GET ")?.split(' ').next()?;
    let url = Url::parse("http://127.0.0.1").ok()?.join(path).ok()?;
    let field = |wanted: &str| {
        let mut fields = url.query_pairs();
        fields.find_map(|(name, value)| (name == wanted).then(|| value.into_owned()))
    };
    let (status, says, answer) = if field("state").as_deref() != Some(state) {
        ("404 Not Found", "There's nothing here.", None)
    } else if let Some(code) = field("code") {
        (
            "200 OK",
            "Done. You can close this page and go back to Friday.",
            Some(Ok(code)),
        )
    } else {
        let name = service.name;
        let mut problem = match field("error").as_deref() {
            Some("access_denied") => format!("{name} says you didn't allow it, so nothing was connected"),
            _ => format!("{name} refused the sign-in; check the client you created there, and try again"),
        };
        if let Some(hint) = service.if_refused {
            problem = format!("{problem}. {hint}");
        }
        (
            "200 OK",
            "Friday isn't signed in. You can close this page.",
            Some(Err(anyhow!(problem))),
        )
    };
    let page = format!("<!doctype html><meta charset=utf-8><title>Friday</title><p>{says}");
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html\r\ncontent-length: {}\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
    answer
}

/// What went wrong on the way, for a sentence that starts with the service's name.
#[derive(Debug)]
struct HttpProblem(&'static str);

impl std::fmt::Display for HttpProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for HttpProblem {}

struct Http(reqwest::Client);

impl Http {
    fn new() -> Result<Self> {
        // Following a redirect could send a secret somewhere else.
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT)
            .timeout(PATIENCE)
            .redirect(Policy::none());
        Ok(Self(client.build()?))
    }
}

impl<'c> AsyncHttpClient<'c> for Http {
    type Error = HttpProblem;
    type Future = std::pin::Pin<Box<dyn Future<Output = Result<HttpResponse, HttpProblem>> + Send + 'c>>;

    fn call(&'c self, request: HttpRequest) -> Self::Future {
        const UNREACHABLE: HttpProblem = HttpProblem("couldn't be reached; check the internet connection");
        Box::pin(async move {
            let request = request.try_into().map_err(|_| UNREACHABLE)?;
            let mut response = self.0.execute(request).await.map_err(|_| UNREACHABLE)?;
            if response.status().is_server_error() {
                return Err(HttpProblem("isn't working right now; Friday will try again later"));
            }
            let mut answer = HttpResponse::new(Vec::new());
            *answer.status_mut() = response.status();
            *answer.headers_mut() = response.headers().clone();
            while let Some(piece) = response.chunk().await.map_err(|_| UNREACHABLE)? {
                answer.body_mut().extend_from_slice(&piece);
                if answer.body().len() > LARGEST_ANSWER {
                    return Err(HttpProblem("sent an answer that was too long"));
                }
            }
            Ok(answer)
        })
    }
}
