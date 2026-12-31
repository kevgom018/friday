//! UPR Outlook (docs/decisions/0028-outlook-two-ways.md). There are two ways to read it: through
//! Microsoft Graph, which has the calendar and the mail but which the university may have to
//! approve, or through a link to the calendar that the user publishes.

mod file;
mod graph;
mod link;

use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use friday_application::ports::SecretStore;
use friday_domain::integrations::Account;
use friday_domain::settings::OutlookSettings;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::oauth::{self, OAuthClient, SavedSignIn, Service, SignIn};
use super::on_this_computer;
use super::serve::Reader;

pub use link::CalendarLink;

/// Only the calendar and the mail, and only to read. The last one lets Friday stay signed in.
const SCOPES: &[&str] = &["Calendars.Read", "Mail.Read", "offline_access"];

/// What the keychain holds: one of the two ways in.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum Saved {
    Link { calendar_link: String },
    SignIn(SavedSignIn),
}

impl Saved {
    pub fn parse(text: &str) -> Result<Self> {
        // Serde's message could quote it.
        serde_json::from_str(text).map_err(|_| {
            anyhow!(
                "the saved sign-in makes no sense; {}",
                super::how_to_sign_in(Account::Outlook)
            )
        })
    }
}

/// Where Microsoft's services are.
struct Addresses {
    sign_in: String,
    token: String,
    graph: String,
}

impl Addresses {
    fn of(settings: &OutlookSettings) -> Result<Self> {
        let tenant = &settings.tenant;
        let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
        if tenant.is_empty() || !tenant.chars().all(is_name) {
            bail!("`tenant` under [outlook] in friday.toml must be a domain such as `upr.edu`, or `organizations`");
        }
        let (login, graph) = match &settings.test_server {
            None => ("https://login.microsoftonline.com", "https://graph.microsoft.com"),
            Some(server) => (on_this_computer(server)?, on_this_computer(server)?),
        };
        Ok(Self {
            sign_in: format!("{login}/{tenant}/oauth2/v2.0/authorize"),
            token: format!("{login}/{tenant}/oauth2/v2.0/token"),
            graph: format!("{graph}/v1.0"),
        })
    }
}

pub(super) fn service(settings: &OutlookSettings) -> Result<Service> {
    let addresses = Addresses::of(settings)?;
    Ok(Service {
        purpose: Account::Outlook.into(),
        name: "Microsoft",
        sign_in: addresses.sign_in,
        token: addresses.token,
        // The only name for this computer that Microsoft's page lets one register for `http`.
        comes_back_to: "localhost",
        scopes: SCOPES,
        // The browser may be signed in to a personal account.
        extra: &[("prompt", "select_account")],
        if_refused: Some(
            "If its page said that an administrator has to approve it, your university doesn't allow \
             this; connect with a calendar link instead",
        ),
    })
}

pub async fn sign_in(settings: &OutlookSettings, client: OAuthClient) -> Result<SignIn> {
    SignIn::begin(service(settings)?, client).await
}

/// Saves the link that the user copied from Outlook, if it is one.
pub fn save_link(settings: &OutlookSettings, secrets: &dyn SecretStore, pasted: &str) -> Result<()> {
    let link = CalendarLink::parse(pasted, settings.test_server.as_deref())?;
    let calendar_link = link.as_str().to_string();
    secrets.set(
        Account::Outlook.as_str(),
        &serde_json::to_string(&Saved::Link { calendar_link })?,
    )
}

/// What the server gets from the daemon.
pub(super) fn credential(settings: &OutlookSettings, access: &oauth::Access) -> Result<Value> {
    Ok(json!({ "token": access.token, "graph": Addresses::of(settings)?.graph }))
}

/// The same, for a link. Checked again: it may come from a variable.
pub(super) fn link_credential(settings: &OutlookSettings, link: &str) -> Result<Value> {
    let link = CalendarLink::parse(link, settings.test_server.as_deref())?;
    Ok(json!({ "calendar_link": link.as_str(), "test_server": settings.test_server }))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Credential {
    Link {
        calendar_link: String,
        test_server: Option<String>,
    },
    Graph {
        token: String,
        graph: String,
    },
}

pub(super) fn reader(credential: Value) -> Result<Arc<dyn Reader>> {
    let credential = serde_json::from_value(credential).map_err(|_| anyhow!("started without a credential"))?;
    Ok(match credential {
        Credential::Link {
            calendar_link,
            test_server,
        } => {
            let link = CalendarLink::parse(&calendar_link, test_server.as_deref())?;
            Arc::new(link::LinkReader::new(link)?)
        }
        Credential::Graph { token, graph } => Arc::new(graph::GraphReader::new(token, graph)?),
    })
}

#[cfg(test)]
mod tests;
