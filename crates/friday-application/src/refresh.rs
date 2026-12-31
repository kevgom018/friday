//! Refreshing an integration when the user asks. Google has two sides with a sign-in each: what
//! Friday reads there, and the calendar that she copies the plan to. To the user it's one Google.

use anyhow::Result;
use friday_domain::integrations::{Account, IntegrationName};

use crate::integrations::{IntegrationService, IntegrationView};
use crate::planning::{CalendarState, CopyService};

pub struct Refreshed {
    pub integration: IntegrationView,
    /// How the plan's calendar went, if this is where the plan is copied to.
    pub plan_calendar: Option<CalendarState>,
}

/// Brings both sides up to date. One that fails doesn't stop or hide the other.
pub async fn refresh(integrations: &IntegrationService, copy: &CopyService, name: &str) -> Result<Refreshed> {
    let account = IntegrationName::new(name).ok().and_then(|name| Account::of(&name));
    let plan = async {
        match account {
            Some(Account::Google) => copy.refresh().await,
            _ => None,
        }
    };
    let (integration, plan_calendar) = tokio::join!(integrations.refresh(name), plan);
    Ok(Refreshed {
        integration: integration?,
        plan_calendar,
    })
}
