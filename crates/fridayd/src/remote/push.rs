//! A device's own notifications. They're not among the messages, because they're about the phone that
//! asks and nothing that the clients on this computer could ask for (docs/decisions/0044-notifications.md).

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use friday_application::notifications::Wish;
use friday_domain::notifications::PushAddress;
use serde::Deserialize;
use serde_json::json;

use super::{Known, Server};

/// As browsers give it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subscription {
    endpoint: String,
    keys: Keys,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Keys {
    p256dh: String,
    auth: String,
}

pub async fn show(State(server): State<Server>, Known(visitor): Known) -> Response {
    match server.friday.notifications().offer(&visitor).await {
        Ok(offer) => {
            let address = offer.address.as_ref().map(PushAddress::as_str);
            Json(json!({ "key": offer.key, "address": address })).into_response()
        }
        Err(err) => failed(&err),
    }
}

pub async fn turn_on(
    State(server): State<Server>,
    Known(visitor): Known,
    body: Result<Json<Subscription>, JsonRejection>,
) -> Response {
    let Ok(Json(Subscription { endpoint, keys })) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let wish = Wish {
        address: endpoint,
        key: keys.p256dh,
        secret: keys.auth,
    };
    match server.friday.notifications().turn_on(&visitor, wish).await {
        Ok(()) => Json(json!({})).into_response(),
        Err(err) => failed(&err),
    }
}

pub async fn turn_off(State(server): State<Server>, Known(visitor): Known) -> Response {
    match server.friday.notifications().turn_off(visitor.device.id).await {
        Ok(()) => Json(json!({})).into_response(),
        Err(err) => failed(&err),
    }
}

fn failed(err: &anyhow::Error) -> Response {
    tracing::warn!("a device's notifications: {err:#}");
    (StatusCode::BAD_GATEWAY, Json(json!({ "problem": format!("{err:#}") }))).into_response()
}
