//! Google Calendar and Gmail, through Google's servers for AI agents (docs/decisions/0026-google-sign-in.md).

mod check;
mod events;
mod mail;
mod plan;
mod reader;
mod tools;

use anyhow::{Result, bail};
use friday_domain::integrations::Account;
use friday_domain::settings::GoogleSettings;
use serde_json::{Value, json};

use super::oauth::{self, OAuthClient, Service, SignIn};
use super::{Purpose, on_this_computer};

pub use check::check;
pub use plan::GooglePlan;
pub use reader::GoogleReader;

/// The narrowest that let Friday do her work. None of them can change anything.
const SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    "https://www.googleapis.com/auth/calendar.events.readonly",
    "https://www.googleapis.com/auth/gmail.readonly",
];

/// To write the plan, in a sign-in of its own (docs/decisions/0033-the-plan-in-google-calendar.md).
/// The first is for finding the calendar called Friday. Google has none for one calendar only, so
/// it's Friday's code that keeps to that one.
const PLAN_SCOPES: &[&str] = &[
    "https://www.googleapis.com/auth/calendar.calendarlist.readonly",
    "https://www.googleapis.com/auth/calendar.events",
];

/// Where Google's services are.
struct Addresses {
    sign_in: String,
    token: String,
    revoke: String,
    /// Google's mail server for AI agents, as programs get it that can't show its questions.
    mail_tools: String,
    /// The same for calendars. It has nothing that deletes.
    calendar_tools: String,
    /// The same, with its questions.
    calendar_with_questions: String,
}

impl Addresses {
    fn of(settings: &GoogleSettings) -> Result<Self> {
        Ok(match &settings.test_server {
            None => Self {
                sign_in: "https://accounts.google.com/o/oauth2/v2/auth".into(),
                token: "https://oauth2.googleapis.com/token".into(),
                revoke: "https://oauth2.googleapis.com/revoke".into(),
                mail_tools: "https://gmailmcp.googleapis.com/mcp/v1self".into(),
                calendar_tools: "https://calendarmcp.googleapis.com/mcp/v1self".into(),
                calendar_with_questions: "https://calendarmcp.googleapis.com/mcp/v1".into(),
            },
            Some(server) => {
                let server = on_this_computer(server)?;
                Self {
                    sign_in: format!("{server}/auth"),
                    token: format!("{server}/token"),
                    revoke: format!("{server}/revoke"),
                    mail_tools: format!("{server}/gmailmcp/mcp/v1self"),
                    calendar_tools: format!("{server}/calendarmcp/mcp/v1self"),
                    calendar_with_questions: format!("{server}/calendarmcp/mcp/v1"),
                }
            }
        })
    }
}

pub(super) fn service(settings: &GoogleSettings) -> Result<Service> {
    let addresses = Addresses::of(settings)?;
    Ok(Service {
        purpose: Account::Google.into(),
        name: "Google",
        sign_in: addresses.sign_in,
        token: addresses.token,
        comes_back_to: "127.0.0.1",
        scopes: SCOPES,
        // Google only gives a refresh token to those who ask this way.
        extra: &[("access_type", "offline"), ("prompt", "consent")],
        if_refused: None,
    })
}

fn service_to_write(settings: &GoogleSettings) -> Result<Service> {
    Ok(Service {
        purpose: Purpose::CopyPlan,
        scopes: PLAN_SCOPES,
        ..service(settings)?
    })
}

pub(super) async fn sign_in_to_write(settings: &GoogleSettings, client: OAuthClient) -> Result<SignIn> {
    SignIn::begin(service_to_write(settings)?, client).await
}

pub async fn sign_in(settings: &GoogleSettings, client: OAuthClient) -> Result<SignIn> {
    SignIn::begin(service(settings)?, client).await
}

/// What the server gets from the daemon.
pub(super) fn credential(settings: &GoogleSettings, access: &oauth::Access) -> Result<Value> {
    let addresses = Addresses::of(settings)?;
    Ok(json!({ "token": access.token, "calendar": addresses.calendar_tools, "mail": addresses.mail_tools }))
}

/// Tells Google that Friday won't need this any more.
pub(super) async fn revoke(settings: &GoogleSettings, refresh_token: &str) -> Result<()> {
    let http = reqwest::Client::builder()
        .connect_timeout(crate::llm::CONNECT)
        .timeout(std::time::Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let request = http
        .post(Addresses::of(settings)?.revoke)
        .form(&[("token", refresh_token)]);
    let sent = request.send().await;
    // An error's text could hold the address, but never what was sent.
    if !sent.is_ok_and(|answer| answer.status().is_success()) {
        bail!("Google didn't confirm; you can remove Friday at https://myaccount.google.com/connections");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
