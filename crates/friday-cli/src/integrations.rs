//! `integrations`: see, connect, disconnect and refresh them, and sign in to accounts.

use std::io::Write;

use anyhow::{Context, Result, bail};
use friday_application::ports::SecretStore;
use friday_domain::integrations::{Account, IntegrationName};
use friday_domain::settings::{Settings, SettingsRepository};
use friday_infrastructure::accounts::oauth::OAuthClient;
use friday_infrastructure::accounts::{self, Purpose, moodle, outlook};
use friday_infrastructure::launch;
use friday_infrastructure::secrets::Keychain;
use friday_infrastructure::settings::TomlSettings;
use friday_protocol::{
    AccountCalendar, ClientMessage, DaemonMessage, Integration, IntegrationState, MailAccount, PlanCalendar,
};

use crate::args::IntegrationCommand;
use crate::link::{Link, Place, unexpected};
use crate::render::{conversation_line, dim, local_time, secret, visible};

pub async fn integrations(place: &Place, command: Option<IntegrationCommand>) -> Result<()> {
    let mut link = Link::open(place).await?;
    let request = match command {
        None => return list(&mut link).await,
        Some(IntegrationCommand::Mail {
            read,
            outlook,
            not_outlook,
        }) => {
            let accounts = mail_accounts(&mut link).await?;
            let Some(read) = read else {
                show_mail_accounts(&accounts);
                println!("{}", dim("Choose one with --read ACCOUNT."));
                return Ok(());
            };
            let account = mail_account(&accounts, &read)?;
            let is_outlook = match (outlook, not_outlook) {
                (false, false) => account.is_outlook,
                (outlook, _) => outlook,
            };
            choose(account, is_outlook)
        }
        Some(IntegrationCommand::Connect { name, saved }) => {
            if let Some(account) = Account::of(&IntegrationName::new(&name)?)
                && !saved
            {
                if account == Account::Mail {
                    return connect_mail(&mut link).await;
                }
                sign_in(place, account).await?;
            }
            ClientMessage::ConnectIntegration { name }
        }
        Some(IntegrationCommand::Disconnect { name, yes }) => {
            if !may_disconnect(&mut link, &name, yes).await? {
                println!("Still connected.");
                return Ok(());
            }
            ClientMessage::DisconnectIntegration { name }
        }
        Some(IntegrationCommand::Calendars { name, read, leave_out }) => {
            return calendars(&mut link, name, &read, &leave_out).await;
        }
        Some(IntegrationCommand::Refresh { name }) => ClientMessage::RefreshIntegration { name },
    };
    change(&mut link, request).await
}

/// Sends it, and says how the integration is doing now.
async fn change(link: &mut Link, request: ClientMessage) -> Result<()> {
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

/// The accounts in the Mail app. The first time, the reply waits for the user.
async fn mail_accounts(link: &mut Link) -> Result<Vec<MailAccount>> {
    println!("Asking the Mail app. If macOS asks whether fridayd may control Mail, choose Allow.");
    match link.request(ClientMessage::ListMailAccounts).await? {
        DaemonMessage::MailAccounts { items } if items.is_empty() => {
            bail!("Mail has no account that's turned on; add one in Mail's settings first")
        }
        DaemonMessage::MailAccounts { items } => Ok(items),
        _ => bail!("fridayd couldn't list the accounts in Mail"),
    }
}

fn show_mail_accounts(accounts: &[MailAccount]) {
    for (index, account) in accounts.iter().enumerate() {
        let mark = if account.chosen { "x" } else { " " };
        let outlook = match (account.is_outlook, account.chosen) {
            (true, true) => dim("  your Outlook mail"),
            (true, false) => dim("  maybe your Outlook mail"),
            (false, _) => String::new(),
        };
        println!("[{mark}] {}. {}{outlook}", index + 1, account.name);
    }
}

/// By its number in the list, or by its name if only one has it.
fn mail_account<'a>(accounts: &'a [MailAccount], given: &str) -> Result<&'a MailAccount> {
    let given = given.trim();
    let same = |account: &&MailAccount| account.name.to_lowercase() == given.to_lowercase();
    let named: Vec<_> = accounts.iter().filter(same).collect();
    if let [one] = named[..] {
        return Ok(one);
    }
    let number = given.parse::<usize>().ok().and_then(|number| number.checked_sub(1));
    match number.and_then(|index| accounts.get(index)) {
        Some(account) if named.is_empty() => Ok(account),
        _ if named.len() > 1 => bail!("{} accounts are called `{given}`; give the number of one", named.len()),
        _ => bail!("Mail has no account `{given}`; see `friday integrations mail`"),
    }
}

fn choose(account: &MailAccount, is_outlook: bool) -> ClientMessage {
    ClientMessage::ChooseMailAccount {
        account: account.id.clone(),
        is_outlook,
    }
}

/// Helps the user choose which account in the Mail app Friday reads.
async fn connect_mail(link: &mut Link) -> Result<()> {
    println!("Friday can read one account that you have in Apple's Mail app on this Mac. She only reads, and");
    println!("never looks at the others.");
    let accounts = mail_accounts(link).await?;
    show_mail_accounts(&accounts);
    let account = mail_account(&accounts, &visible("Which one? Type its number: ")?)?;
    let (hint, default) = if account.is_outlook {
        ("Y/n", true)
    } else {
        ("y/N", false)
    };
    let answer = visible(&format!(
        "Is it your university's mail, the one you call Outlook? [{hint}] "
    ))?;
    let is_outlook = match answer.trim().to_lowercase().as_str() {
        "" => default,
        answer => matches!(answer, "y" | "yes"),
    };
    change(link, choose(account, is_outlook)).await
}

/// Says what goes with it, and asks. Only Google's copies go (docs/decisions/0039).
async fn may_disconnect(link: &mut Link, name: &str, yes: bool) -> Result<bool> {
    let forgotten = IntegrationName::new(name).ok().and_then(|name| Account::of(&name));
    if !forgotten.is_some_and(Account::is_forgotten_when_disconnected) {
        return Ok(true);
    }
    let preview = ClientMessage::PreviewDisconnect { name: name.into() };
    let DaemonMessage::DisconnectPreview {
        events,
        with_notes,
        chats,
        stops_plan_copy,
    } = link.request(preview).await?
    else {
        bail!("fridayd couldn't say what disconnecting deletes");
    };
    println!(
        "This deletes the {events} events that Friday copied from {name}, and your notes on {with_notes} of them."
    );
    println!("Nothing changes in {name} itself.");
    if stops_plan_copy {
        println!("It takes back everything that it allowed Friday, so the copy of your plan there probably stops too.");
        println!("If it does, `friday plan calendar on` signs in again.");
    }
    if !chats.is_empty() {
        println!("Friday read something from {name} in these chats. They stay until you delete them");
        println!("(`friday delete CHAT`):");
        for chat in &chats {
            println!("  {}", conversation_line(chat));
        }
    }
    if yes {
        return Ok(true);
    }
    print!("Disconnect {name}? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

/// Shows the calendars of an account, after changing which ones are read if the user said so.
async fn calendars(link: &mut Link, name: String, read: &[String], leave_out: &[String]) -> Result<()> {
    let DaemonMessage::Integrations { items } = link.request(ClientMessage::ListIntegrations).await? else {
        bail!("fridayd couldn't list the integrations");
    };
    let found = items.into_iter().find(|integration| integration.name == name);
    let mut integration = found.with_context(|| format!("no integration named `{name}`"))?;
    if !read.is_empty() || !leave_out.is_empty() {
        let calendars = choice(&integration.calendars, read, leave_out)?;
        match link.request(ClientMessage::ChooseCalendars { name, calendars }).await? {
            DaemonMessage::Integration { integration: now, .. } => integration = now,
            other => return unexpected(other),
        }
    }
    if integration.calendars.is_empty() {
        println!("There are no calendars to choose from. Only Google has them, once it's connected.");
        return Ok(());
    }
    for calendar in &integration.calendars {
        let mark = if calendar.chosen { "x" } else { " " };
        let why = if calendar.busy_only {
            dim("  only shows when somebody is busy")
        } else {
            String::new()
        };
        println!("[{mark}] {}{why}", calendar.name);
    }
    println!("{}", dim("Change it with --read CALENDAR and --leave-out CALENDAR."));
    match integration.problem {
        Some(problem) => bail!(problem),
        None => Ok(()),
    }
}

/// The ids of the calendars to read, after the user's changes. They name them as they're shown.
fn choice(all: &[AccountCalendar], read: &[String], leave_out: &[String]) -> Result<Vec<String>> {
    let named = |name: &String| {
        let same = |calendar: &&AccountCalendar| {
            calendar.id == *name || calendar.name.to_lowercase() == name.trim().to_lowercase()
        };
        let found: Vec<_> = all.iter().filter(same).collect();
        match found[..] {
            [] => bail!("there's no calendar called `{name}`"),
            [one] => Ok(one),
            // Only then does it help to see them.
            _ => {
                let ids: Vec<_> = found.iter().map(|calendar| calendar.id.as_str()).collect();
                bail!(
                    "{} calendars are called `{name}`; give one of these instead: {}",
                    ids.len(),
                    ids.join(", ")
                )
            }
        }
    };
    let mut chosen: Vec<_> = all.iter().filter(|calendar| calendar.chosen).collect();
    for name in read {
        chosen.push(named(name)?);
    }
    for name in leave_out {
        let out = named(name)?;
        chosen.retain(|calendar| calendar.id != out.id);
    }
    let mut ids: Vec<_> = chosen.iter().map(|calendar| calendar.id.clone()).collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

/// How each side went, and everything that's wrong. A problem of one doesn't hide the other.
fn outcome(integration: &Integration, plan: Option<&PlanCalendar>) -> (String, Vec<String>) {
    let mut said = line(integration);
    let mut problems = Vec::from_iter(integration.problem.clone());
    said.push_str(&about_calendars(integration));
    said.push_str(&about_mail(integration));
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

/// Which account in the Mail app is read. Nothing for the others.
fn about_mail(integration: &Integration) -> String {
    match &integration.mail_account {
        Some(chosen) if chosen.is_outlook => {
            format!("\n  reading `{}` in the Mail app, your Outlook mail", chosen.name)
        }
        Some(chosen) => format!("\n  reading `{}` in the Mail app", chosen.name),
        None => String::new(),
    }
}

/// How many calendars are read, and what the account keeps to itself. Nothing for the others.
fn about_calendars(integration: &Integration) -> String {
    let all = integration.calendars.len();
    let mut said = String::new();
    if all > 0 {
        let chosen = integration.calendars.iter().filter(|calendar| calendar.chosen).count();
        let how = format!("friday integrations calendars {}", integration.name);
        said.push_str(&format!("\n  reading {chosen} of {all} calendars; choose with `{how}`"));
    }
    if let Some(events) = integration.held_back {
        said.push_str(&format!(
            "\n  {} doesn't let programs like Friday read {events} events that it did before; they stay as she last\n  \
             saw them, so look there for changes",
            integration.name
        ));
    }
    said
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
                    println!("1. Open this page, choose or create a project, and create a client for a Desktop app");
                    println!("   for an AI-powered agent. The page also turns on the APIs that Friday needs:");
                    println!(
                        "   https://console.cloud.google.com/auth/overview/personal?apis=ws,wsmcp,tasksmcp&clientType=desktop&isAgent=true"
                    );
                    println!("2. Keep its client ID and secret: Google shows the secret only once.");
                    println!("The steps are under \"Connect Google\" in docs/operations.md.");
                    OAuthClient::new(
                        &visible("Client ID: ")?,
                        Some(&secret("Client secret (input hidden): ")?),
                    )?
                }
            };
            sign_in_with_browser(&settings, account.into(), client).await?;
        }
        // It has its own way: `connect_mail`.
        Account::Mail => bail!("choose an account with `friday integrations mail`"),
        Account::Outlook => {
            println!("There are two ways to let Friday read your university's Outlook:");
            println!("- A calendar link: only the calendar. In Outlook on the web, open Settings → Calendar →");
            println!("  Shared calendars, publish your calendar with all its details, and copy the ICS link.");
            println!("  Whoever has that link can read your calendar, so don't give it to anyone.");
            println!("  On a Mac, add the mail from the Mail app: `friday integrations connect mail`.");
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
                println!(
                    "{}{}{}",
                    line(integration),
                    about_calendars(integration),
                    about_mail(integration)
                );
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
            calendars: Vec::new(),
            held_back: None,
            mail_account: None,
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

    #[test]
    fn an_account_in_mail_is_chosen_by_its_name_or_number() {
        let account = |id: &str, name: &str| MailAccount {
            id: id.into(),
            name: name.into(),
            chosen: false,
            is_outlook: false,
        };
        let all = [
            account("a", "University"),
            account("b", "Home"),
            account("c", "Home"),
            account("d", "1"),
        ];
        let id = |given: &str| mail_account(&all, given).map(|account| account.id.as_str()).ok();
        assert_eq!(id(" university "), Some("a"));
        assert_eq!(id("2"), Some("b"));
        assert_eq!(id("1"), Some("d"), "a name comes first");
        for bad in ["home", "0", "9", "Work", ""] {
            assert_eq!(id(bad), None, "{bad}");
        }
    }

    #[test]
    fn calendars_are_chosen_by_name() {
        let calendar = |id: &str, name: &str, chosen| AccountCalendar {
            id: id.into(),
            name: name.into(),
            chosen,
            busy_only: false,
        };
        let all = [
            calendar("1", "Me", true),
            calendar("2", "Classes", false),
            calendar("3", "Family", true),
            calendar("4", "Family", false),
        ];
        let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        assert_eq!(
            choice(&all, &names(&["classes", "Me"]), &names(&["3"])).unwrap(),
            ["1", "2"]
        );
        assert!(
            choice(&all, &names(&["Family"]), &[])
                .unwrap_err()
                .to_string()
                .contains("3, 4")
        );
        assert!(choice(&all, &names(&["Work"]), &[]).is_err());
    }
}
