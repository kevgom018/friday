//! `integrations`: see, connect, disconnect and refresh them, and sign in to accounts.

use anyhow::{Result, bail};
use friday_application::ports::SecretStore;
use friday_domain::integrations::{Account, IntegrationName};
use friday_domain::settings::{Settings, SettingsRepository};
use friday_infrastructure::accounts::oauth::OAuthClient;
use friday_infrastructure::accounts::{self, Purpose, moodle, outlook};
use friday_infrastructure::launch;
use friday_infrastructure::secrets::Keychain;
use friday_infrastructure::settings::TomlSettings;
use friday_protocol::{ClientMessage, DaemonMessage, Integration, IntegrationState, PlanCalendar};

use crate::args::IntegrationCommand;
use crate::link::{Link, Place, unexpected};
use crate::render::{dim, local_time, secret, visible};

pub async fn integrations(place: &Place, command: Option<IntegrationCommand>) -> Result<()> {
    let mut link = Link::open(place).await?;
    let request = match command {
        None => return list(&mut link).await,
        Some(IntegrationCommand::Connect { name, saved }) => {
            if let Some(account) = Account::of(&IntegrationName::new(&name)?)
                && !saved
            {
                sign_in(place, account).await?;
            }
            ClientMessage::ConnectIntegration { name }
        }
        Some(IntegrationCommand::Disconnect { name }) => ClientMessage::DisconnectIntegration { name },
        Some(IntegrationCommand::Refresh { name }) => ClientMessage::RefreshIntegration { name },
    };
    match link.request(request).await? {
        DaemonMessage::Integration {
            integration,
            plan_calendar,
        } => {
            let (said, problems) = outcome(&integration, plan_calendar.as_ref());
            println!("{said}");
            // A script should notice, so a problem is also a failed command.
            if !problems.is_empty() {
                bail!(problems.join("\n"));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

/// How each side went, and everything that's wrong. A problem of one doesn't hide the other.
fn outcome(integration: &Integration, plan: Option<&PlanCalendar>) -> (String, Vec<String>) {
    let mut said = line(integration);
    let mut problems = Vec::from_iter(integration.problem.clone());
    if let Some(plan) = plan {
        let state = if plan.problem.is_none() {
            "up to date"
        } else {
            "not working"
        };
        said.push_str(&format!("\n{:<16} {state}", "your plan there"));
        problems.extend(plan.problem.iter().map(|problem| format!("your plan there: {problem}")));
    }
    (said, problems)
}

/// Helps the user sign in, and saves what Friday needs in the keychain. The daemon only hears
/// that it's there.
async fn sign_in(place: &Place, account: Account) -> Result<()> {
    let settings = TomlSettings::locate(place.config.as_deref())?.load().await?;
    match account {
        Account::Moodle => {
            let sign_in = moodle::SignIn::begin(&settings.moodle)?;
            let address = sign_in.address();
            println!("1. Sign in to Moodle in your browser. If it doesn't open, go to:\n   {address}");
            println!("2. On the page that follows, copy the address of the link that opens the app");
            println!("   (right-click it, then Copy Link). It starts with friday://token=");
            println!("3. Paste it here. It lets Friday read your Moodle, so don't give it to anyone.");
            launch::browser(&address);
            let token = sign_in.token(&secret("Link (input hidden): ")?)?;
            Keychain::open().set(account.as_str(), &token)?;
        }
        Account::Google => {
            let client = match saved_client(account) {
                Some(client) => client,
                None => {
                    println!("Friday reads Google through a client of your own, which you create once:");
                    println!("1. Go to https://console.cloud.google.com/auth/overview/personal and create a");
                    println!("   project with a client for a Desktop app.");
                    println!("2. Keep its client ID and secret: Google shows the secret only once.");
                    println!("3. Enable the Gmail API and the Google Calendar API for that project:");
                    println!("   https://console.cloud.google.com/apis/library");
                    OAuthClient::new(
                        &visible("Client ID: ")?,
                        Some(&secret("Client secret (input hidden): ")?),
                    )?
                }
            };
            sign_in_with_browser(&settings, account.into(), client).await?;
        }
        Account::Outlook => {
            println!("There are two ways to let Friday read your university's Outlook:");
            println!("- A calendar link: only the calendar. In Outlook on the web, open Settings → Calendar →");
            println!("  Shared calendars, publish your calendar with all its details, and copy the ICS link.");
            println!("  Whoever has that link can read your calendar, so don't give it to anyone.");
            println!("- Microsoft's sign-in: the calendar and the mail. Most universities have to approve it.");
            let link = secret("Paste the ICS link, or press Enter for Microsoft's sign-in (input hidden): ")?;
            if !link.trim().is_empty() {
                outlook::save_link(&settings.outlook, &Keychain::open(), &link)?;
            } else {
                let client = match saved_client(account) {
                    Some(client) => client,
                    None => {
                        println!("Friday signs in through a client of your own, which you create once. The steps");
                        println!("are under \"Connect Outlook\" in docs/operations.md.");
                        OAuthClient::new(&visible("Application (client) ID: ")?, None)?
                    }
                };
                sign_in_with_browser(&settings, account.into(), client).await?;
            }
        }
    }
    println!("Saved in the OS keychain. Reading {account}…");
    Ok(())
}

/// Signs in to write the plan to Google Calendar. It's apart from the sign-in that reads.
pub async fn sign_in_to_copy_plan(place: &Place) -> Result<()> {
    let settings = TomlSettings::locate(place.config.as_deref())?.load().await?;
    let client = match saved_client(Purpose::CopyPlan) {
        Some(client) => client,
        None => {
            println!("Friday writes your plan to a calendar that you make for her. Once, you need:");
            println!("1. In Google Calendar, a new calendar called Friday.");
            println!("2. In Google Cloud, a second client for a Desktop app, for an AI-powered agent, and the");
            println!("   Google Calendar MCP API turned on. The project you have for Friday will do: select it");
            println!("   on this page, which does both:");
            println!(
                "   https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true"
            );
            println!("The steps are under \"The plan in Google Calendar\" in docs/operations.md.");
            OAuthClient::new(
                &visible("Client ID: ")?,
                Some(&secret("Client secret (input hidden): ")?),
            )?
        }
    };
    println!("Google will say that Friday can change events in your calendars, because it has nothing");
    println!("narrower. Friday only writes to the one called Friday, and only deletes events she made.");
    sign_in_with_browser(&settings, Purpose::CopyPlan, client).await?;
    println!("Saved in the OS keychain.");
    Ok(())
}

/// The one the user gave before, if any.
fn saved_client(purpose: impl Into<Purpose>) -> Option<OAuthClient> {
    let purpose = purpose.into();
    let client = OAuthClient::saved(&Keychain::open(), purpose)?;
    println!("Using the client you gave before. To give another, run");
    println!("`friday auth remove {purpose}-client` first.");
    Some(client)
}

async fn sign_in_with_browser(settings: &Settings, purpose: Purpose, client: OAuthClient) -> Result<()> {
    let sign_in = accounts::begin_sign_in(purpose, settings, client.clone()).await?;
    println!("Sign in in your browser, and allow everything it asks for.");
    if let Purpose::Read(_) = purpose {
        println!("Friday can only read.");
    }
    println!("If it doesn't open, go to:\n   {}", sign_in.address());
    launch::browser(sign_in.address());
    let saved = sign_in.finish().await?;
    let keychain = Keychain::open();
    client.save(&keychain, purpose)?;
    saved.save(&keychain, purpose)
}

async fn list(link: &mut Link) -> Result<()> {
    match link.request(ClientMessage::ListIntegrations).await? {
        DaemonMessage::Integrations { items } => {
            for integration in &items {
                println!("{}", line(integration));
                if let Some(problem) = &integration.problem {
                    println!("  {problem}");
                }
            }
            println!("{}", dim("Add others under [integrations.NAME] in friday.toml."));
            Ok(())
        }
        other => unexpected(other),
    }
}

pub fn line(integration: &Integration) -> String {
    let state = match integration.state {
        IntegrationState::Disconnected => "not connected",
        IntegrationState::Connected => "connected",
        IntegrationState::Failing => "not working",
    };
    let mut line = format!("{:<16} {state:<14}", integration.name);
    if integration.state != IntegrationState::Disconnected {
        let answered = integration.last_refresh.as_deref().map(local_time);
        // Some accounts have none of their own: they're read through the schedule and the mail.
        let tools = match integration.tools {
            0 if integration.account => String::new(),
            tools => format!("{tools} tools, "),
        };
        let details = format!("{tools}last refresh {}", answered.as_deref().unwrap_or("never"));
        line.push_str(&dim(&details));
    }
    line.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_says_how_both_sides_of_google_went() {
        let google = |problem: Option<&str>| Integration {
            name: "google".into(),
            account: true,
            state: IntegrationState::Connected,
            problem: problem.map(str::to_string),
            last_refresh: None,
            tools: 0,
        };
        let plan = |problem: Option<&str>| PlanCalendar {
            problem: problem.map(str::to_string),
            synced_at: None,
            leftovers: 0,
            asking: 0,
        };
        let (said, problems) = outcome(&google(None), Some(&plan(None)));
        assert!(said.ends_with("\nyour plan there  up to date"), "{said}");
        assert!(problems.is_empty());
        let (said, problems) = outcome(&google(Some("offline")), Some(&plan(Some("sign in again"))));
        assert!(said.ends_with("not working"), "{said}");
        assert_eq!(problems, ["offline", "your plan there: sign in again"]);
        let (said, problems) = outcome(&google(Some("offline")), Some(&plan(None)));
        assert!(said.ends_with("up to date") && problems == ["offline"], "{said}");
        assert!(!outcome(&google(None), None).0.contains("plan"));
    }
}
