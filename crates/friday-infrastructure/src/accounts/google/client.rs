//! Google's API, and what its refusals mean.

use anyhow::{Result, anyhow};
use friday_domain::integrations::Account;
use reqwest::StatusCode;
use serde_json::Value;

use crate::accounts::api::{Api, too_often};
use crate::accounts::how_to_sign_in;

pub fn client(token: String) -> Result<Api> {
    Api::new(Account::Google, "Google", token, &[], explain)
}

fn explain(status: StatusCode, error: &Value) -> Option<anyhow::Error> {
    if status != StatusCode::FORBIDDEN {
        return None;
    }
    let lists = ["errors", "details"]
        .into_iter()
        .filter_map(|list| error[list].as_array());
    let mut reasons = lists.flatten().filter_map(|one| one["reason"].as_str());
    reasons.find_map(|reason| match reason {
        "accessNotConfigured" | "SERVICE_DISABLED" => Some(anyhow!(
            "your Google Cloud project doesn't have the Gmail API and the Google Calendar API turned on; \
             enable both at https://console.cloud.google.com/apis/library, wait a few minutes and refresh"
        )),
        "insufficientPermissions" | "ACCESS_TOKEN_SCOPE_INSUFFICIENT" => Some(anyhow!(
            "Google says you didn't allow everything Friday needs; {}, and tick every box",
            how_to_sign_in(Account::Google)
        )),
        "rateLimitExceeded" | "userRateLimitExceeded" | "RATE_LIMIT_EXCEEDED" => Some(too_often("Google")),
        _ => None,
    })
}
