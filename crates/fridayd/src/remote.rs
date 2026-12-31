//! The door for the user's devices: a web server on this computer that Tailscale brings them to. It's
//! closed until the user opens it (docs/decisions/0042-paired-devices.md).
//!
//! Every program on this computer can reach the port, and so can every device in the user's tailnet. So
//! nothing here counts as an introduction except the token that a device got when it was paired.

mod app;
mod door;
mod push;
mod socket;

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, FromRequestParts, Request, State, WebSocketUpgrade};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use friday_application::devices::{Listening, Visitor};
use friday_core::Friday;
use friday_domain::devices::{Refused, RemoteAddress};
use friday_protocol::PROTOCOL_VERSION;
use serde::Deserialize;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use door::Door;

/// With this prefix, a browser takes the cookie only from this very address, and only encrypted.
const COOKIE: &str = "__Host-friday";
/// Browsers keep a cookie for 400 days at most. Whether it still counts is decided here.
const COOKIE_DAYS: u32 = 400;
/// For a port that's in use.
const RETRY: Duration = Duration::from_secs(30);
/// Where a phone's notifications go, with their keys.
const LONGEST_BODY: usize = 2048;

#[derive(Clone)]
struct Server {
    friday: Arc<Friday>,
    address: RemoteAddress,
    /// Remote access was turned off, or moved.
    closed: CancellationToken,
}

/// Opens and closes the door as the user says, for as long as the daemon runs.
pub async fn keep_listening(friday: Arc<Friday>) {
    let devices = friday.devices().clone();
    loop {
        let settings = match devices.settings().await {
            Ok(settings) => settings,
            Err(err) => {
                devices.now_listening(Listening::Failed(format!("{err:#}")));
                devices.remote_changed().await;
                continue;
            }
        };
        let (true, Some(address)) = (settings.enabled, settings.address()) else {
            devices.now_listening(Listening::Off);
            devices.remote_changed().await;
            continue;
        };
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, settings.port)).await {
            Ok(listener) => listener,
            Err(err) => {
                let problem = format!("couldn't listen on port {}: {err}", settings.port);
                tracing::warn!("devices can't reach Friday: {problem}");
                devices.now_listening(Listening::Failed(problem));
                tokio::select! {
                    () = tokio::time::sleep(RETRY) => {}
                    () = devices.remote_changed() => {}
                }
                continue;
            }
        };
        tracing::info!(
            "devices can reach Friday through port {} of this computer",
            settings.port
        );
        devices.now_listening(Listening::On);
        let server = Server {
            friday: friday.clone(),
            address,
            closed: CancellationToken::new(),
        };
        // Closes every connection when it's dropped, however that happens.
        let _closing = server.closed.clone().drop_guard();
        let changed = async {
            loop {
                devices.remote_changed().await;
                if devices.settings().await.ok().as_ref() != Some(&settings) {
                    return;
                }
            }
        };
        let served = axum::serve(Door::new(listener, server.closed.clone()), router(server));
        tokio::select! {
            result = served => if let Err(err) = result {
                tracing::warn!("devices can't reach Friday: {err}");
            },
            () = changed => {}
        }
    }
}

fn router(server: Server) -> Router {
    Router::new()
        .route("/pair", post(pair))
        .route("/session", get(session))
        .route("/ws", get(open_socket))
        .route("/push", get(push::show).put(push::turn_on).delete(push::turn_off))
        .fallback(get(app::file))
        .layer(DefaultBodyLimit::max(LONGEST_BODY))
        .layer(middleware::from_fn_with_state(server.clone(), check))
        .with_state(server)
}

/// What's asked of every request before anything looks at it.
async fn check(State(server): State<Server>, request: Request, next: Next) -> Response {
    let mut response = match refusal(&server, request.method(), request.headers(), request.uri().path()) {
        Some(status) => status.into_response(),
        None => next.run(request).await,
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
        (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'",
        ),
    ] {
        headers.entry(name).or_insert(HeaderValue::from_static(value));
    }
    response
}

fn refusal(server: &Server, method: &Method, headers: &HeaderMap, path: &str) -> Option<StatusCode> {
    if server.closed.is_cancelled() {
        return Some(StatusCode::SERVICE_UNAVAILABLE);
    }
    // Tailscale says so when a request came from the public internet. Friday is never meant to be there.
    if headers.contains_key("tailscale-funnel-request") {
        return Some(StatusCode::FORBIDDEN);
    }
    let one = |name| {
        let mut values = headers.get_all(name).iter();
        values.next().filter(|_| values.next().is_none())?.to_str().ok()
    };
    // Another name that leads here would be a page's way around the browser's rules (DNS rebinding).
    if !one(header::HOST).is_some_and(|host| host.eq_ignore_ascii_case(server.address.host())) {
        return Some(StatusCode::MISDIRECTED_REQUEST);
    }
    // Browsers say which page is asking, and a page can't change that.
    let must_say = method != Method::GET || path == "/ws";
    let is_ours = one(header::ORIGIN) == Some(server.address.origin());
    if !is_ours && (must_say || headers.contains_key(header::ORIGIN)) {
        return Some(StatusCode::FORBIDDEN);
    }
    None
}

/// A device that showed its token.
struct Known(Visitor);

impl FromRequestParts<Server> for Known {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, server: &Server) -> Result<Self, StatusCode> {
        let token = token(&parts.headers).ok_or(StatusCode::UNAUTHORIZED)?;
        match server.friday.devices().recognize(token).await {
            Ok(Some(visitor)) => Ok(Self(visitor)),
            Ok(None) => Err(StatusCode::UNAUTHORIZED),
            Err(err) => {
                tracing::warn!("couldn't look up a device: {err:#}");
                Err(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}

fn token(headers: &HeaderMap) -> Option<&str> {
    let cookies = headers.get_all(header::COOKIE).iter();
    cookies
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .find_map(|cookie| cookie.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    code: String,
}

async fn pair(State(server): State<Server>, body: Result<Json<Code>, JsonRejection>) -> Response {
    let Ok(Json(Code { code })) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let refused = |problem: &str| (StatusCode::FORBIDDEN, Json(json!({ "problem": problem }))).into_response();
    match server.friday.devices().pair(&code).await {
        Ok(Ok(token)) => ([(header::SET_COOKIE, cookie(&token))], Json(json!({}))).into_response(),
        Ok(Err(Refused::Wrong)) => refused("wrong"),
        Ok(Err(Refused::Over)) => refused("over"),
        Err(err) => {
            tracing::warn!("couldn't pair a device: {err:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn cookie(token: &str) -> String {
    let seconds = COOKIE_DAYS * 24 * 60 * 60;
    format!("{COOKIE}={token}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={seconds}")
}

/// Whether this device is still paired. A browser doesn't tell a page why a WebSocket was refused. The
/// cookie's days begin again, so that a device in use never has to be paired again because of them.
async fn session(Known(visitor): Known, headers: HeaderMap) -> Response {
    let name = visitor.device.name.as_str();
    let again = token(&headers).map(|token| AppendHeaders([(header::SET_COOKIE, cookie(token))]));
    (again, Json(json!({ "device": name, "protocol": PROTOCOL_VERSION }))).into_response()
}

async fn open_socket(State(server): State<Server>, Known(visitor): Known, upgrade: WebSocketUpgrade) -> Response {
    let Some(visit) = server.friday.devices().visit(&visitor) else {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    };
    upgrade
        .max_message_size(socket::LONGEST_MESSAGE)
        .max_frame_size(socket::LONGEST_MESSAGE)
        .on_upgrade(move |socket| async move {
            socket::converse(server.friday, visitor, socket, server.closed).await;
            drop(visit);
        })
}
