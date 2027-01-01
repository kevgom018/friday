//! **Integrations**: outside services Friday can read, such as a calendar or a course site.
//! Each runs as a separate program (an MCP server, docs/decisions/0009). The user connects
//! one on purpose: until then, being listed in the settings starts nothing.

use std::collections::HashSet;
use std::fmt;

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::shared::{Timestamp, aggregate, named_enum};

/// What the user calls an integration, such as `weather`. It becomes part of its tools'
/// names, so it's kept to what every model provider accepts there.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct IntegrationName(String);

const LONGEST_NAME: usize = 24;

impl IntegrationName {
    pub fn new(text: &str) -> Result<Self> {
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        let text = text.trim();
        if text.is_empty() || text.len() > LONGEST_NAME || !text.chars().all(allowed) {
            bail!("`{text}` can't name an integration; use up to {LONGEST_NAME} lowercase letters, digits and hyphens");
        }
        Ok(Self(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IntegrationName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for IntegrationName {
    type Error = anyhow::Error;
    fn try_from(text: String) -> Result<Self> {
        Self::new(&text)
    }
}

impl From<IntegrationName> for String {
    fn from(name: IntegrationName) -> Self {
        name.0
    }
}

named_enum!(
    /// An account that Friday reads with a server of her own. The user signs in to it, and
    /// nothing has to be written in the settings.
    Account {
        Moodle = "moodle",
        /// Google Calendar and Gmail.
        Google = "google",
        /// The university's: its calendar, and its mail if the university allows that.
        Outlook = "outlook",
        /// One account in Apple's Mail app on this Mac, whichever service it's of. Only its mail.
        Mail = "mail",
    }
);

impl Account {
    /// Whether it can come with a mailbox.
    pub fn has_mail(self) -> bool {
        match self {
            Self::Google | Self::Outlook | Self::Mail => true,
            Self::Moodle => false,
        }
    }

    /// Whether what it has is copied to Friday's records, again and again. Otherwise it's only read when
    /// somebody asks.
    pub fn is_copied(self) -> bool {
        self != Self::Mail
    }

    /// Whether the plan is copied to a calendar there, if the user wants a copy.
    pub fn has_the_plans_copy(self) -> bool {
        self == Self::Google
    }

    /// Whether what was copied from it goes when the user disconnects it. Google's terms for
    /// programs like Friday ask for that (docs/decisions/0039-reading-google-calendar-over-mcp.md).
    pub fn is_forgotten_when_disconnected(self) -> bool {
        self == Self::Google
    }

    /// What it's called among the integrations.
    pub fn integration(self) -> IntegrationName {
        IntegrationName(self.as_str().to_string())
    }

    pub fn of(name: &IntegrationName) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|account| account.as_str() == name.as_str())
    }
}

named_enum!(IntegrationState {
    Disconnected = "disconnected",
    Connected = "connected",
    /// Connected, but the last refresh failed.
    Failing = "failing",
});

/// One of an account's calendars. Friday only reads those that the user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCalendar {
    pub id: String,
    pub name: String,
    pub chosen: bool,
    /// It only says when somebody is busy, so there's nothing to read.
    pub busy_only: bool,
}

/// An account in the Mac's Mail app, as Mail lists it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundMailAccount {
    pub id: String,
    pub name: String,
    /// It's of a kind that Mail doesn't name, which is how it says Microsoft Exchange. Only a guess: the
    /// user decides.
    pub may_be_outlook: bool,
}

/// The one account in Mail that the user lets Friday read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailAccount {
    pub id: String,
    pub name: String,
    /// It's what the user calls their Outlook mail.
    pub is_outlook: bool,
}

/// A calendar as the account lists it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundCalendar {
    pub id: String,
    pub name: String,
    /// The one that the account comes with.
    pub main: bool,
    /// `None` if it wasn't read, which is when that shows.
    pub busy_only: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationRecord {
    pub name: IntegrationName,
    pub connected: bool,
    /// The last time it answered.
    pub last_refresh: Option<Timestamp>,
    /// What went wrong the last time, for the user.
    pub problem: Option<String>,
    /// Empty until the account was read, and for those where there's nothing to choose.
    pub calendars: Vec<AccountCalendar>,
    /// How many events the account has but doesn't let Friday read any more. They stay as she last
    /// saw them.
    pub held_back: u32,
    /// Only for [`Account::Mail`], once the user has chosen.
    pub mail_account: Option<MailAccount>,
}

/// One integration, and whether the user has connected it.
#[derive(Debug, Clone, PartialEq)]
pub struct Integration {
    state: IntegrationRecord,
}

aggregate!(Integration, IntegrationRecord);

impl Integration {
    /// One the user has listed but never connected.
    pub fn new(name: IntegrationName) -> Self {
        Self::restore(IntegrationRecord {
            name,
            connected: false,
            last_refresh: None,
            problem: None,
            calendars: Vec::new(),
            held_back: 0,
            mail_account: None,
        })
    }

    pub fn state(&self) -> IntegrationState {
        match (self.connected, &self.problem) {
            (false, _) => IntegrationState::Disconnected,
            (true, None) => IntegrationState::Connected,
            (true, Some(_)) => IntegrationState::Failing,
        }
    }

    /// The user connected it, and it answered.
    pub fn connect(&mut self, now: Timestamp) {
        self.state.connected = true;
        self.state.last_refresh = Some(now);
        self.state.problem = None;
    }

    pub fn disconnect(&mut self) {
        self.state.connected = false;
        self.state.last_refresh = None;
        self.state.problem = None;
        self.state.calendars.clear();
        self.state.held_back = 0;
        self.state.mail_account = None;
    }

    /// The user's choice: this one and no other.
    pub fn choose_mail_account(&mut self, account: MailAccount) {
        self.state.mail_account = Some(account);
    }

    /// The ids of the calendars to read. `None` before the first time, when all have to be looked at
    /// to know which ones the user wants.
    pub fn chosen_calendars(&self) -> Option<Vec<String>> {
        let chosen = self.calendars.iter().filter(|calendar| calendar.chosen);
        (!self.calendars.is_empty()).then(|| chosen.map(|calendar| calendar.id.clone()).collect())
    }

    /// Takes over the calendars that the account lists now. The first time, Friday goes on with those
    /// that already have events here (`in_use`), and the account's main one. After that, a new
    /// one waits until the user chooses it.
    pub fn see_calendars(&mut self, found: &[FoundCalendar], in_use: &HashSet<String>) {
        let before = std::mem::take(&mut self.state.calendars);
        let seen = |calendar: &FoundCalendar| {
            let known = before.iter().find(|known| known.id == calendar.id);
            let busy_only = calendar
                .busy_only
                .unwrap_or_else(|| known.is_some_and(|known| known.busy_only));
            let wanted = match known {
                Some(known) => known.chosen,
                None => before.is_empty() && (calendar.main || in_use.contains(&calendar.id)),
            };
            AccountCalendar {
                id: calendar.id.clone(),
                name: calendar.name.clone(),
                chosen: wanted && !busy_only,
                busy_only,
            }
        };
        self.state.calendars = found.iter().map(seen).collect();
    }

    /// The next time counts as the first.
    pub fn disregard_calendars(&mut self) {
        self.state.calendars.clear();
    }

    /// The user's choice: these and no others.
    pub fn choose_calendars(&mut self, ids: &[String]) -> Result<()> {
        self.expect_connected()?;
        if self.calendars.is_empty() {
            bail!("`{}` has no calendars to choose from", self.name);
        }
        for id in ids {
            let known = self.calendars.iter().find(|calendar| calendar.id == *id);
            let Some(known) = known else {
                bail!("`{}` doesn't have that calendar any more; refresh it", self.name);
            };
            if known.busy_only {
                bail!(
                    "the calendar `{}` only shows when somebody is busy, so there's nothing to read",
                    known.name
                );
            }
        }
        for calendar in &mut self.state.calendars {
            calendar.chosen = ids.contains(&calendar.id);
        }
        Ok(())
    }

    pub fn hold_back(&mut self, events: usize) {
        self.state.held_back = u32::try_from(events).unwrap_or(u32::MAX);
    }

    pub fn refreshed(&mut self, now: Timestamp) -> Result<()> {
        self.expect_connected()?;
        self.connect(now);
        Ok(())
    }

    /// It didn't answer. It stays connected, and `last_refresh` keeps saying when it last did.
    pub fn failed(&mut self, problem: &str) -> Result<()> {
        self.expect_connected()?;
        self.state.problem = Some(problem.to_string());
        Ok(())
    }

    pub fn expect_connected(&self) -> Result<()> {
        if !self.connected {
            bail!(
                "`{0}` isn't connected; connect it first (`friday integrations connect {0}`)",
                self.name
            );
        }
        Ok(())
    }
}

#[async_trait]
pub trait IntegrationRepository: Send + Sync {
    /// Those the user has ever connected.
    async fn list(&self) -> Result<Vec<Integration>>;
    async fn save(&self, integration: &Integration) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_have_names_that_integrations_can_have() {
        for account in Account::ALL {
            let name = IntegrationName::new(account.as_str()).unwrap();
            assert_eq!(name, account.integration());
            assert_eq!(Account::of(&name), Some(*account));
        }
        assert_eq!(Account::of(&IntegrationName::new("weather").unwrap()), None);
    }

    #[test]
    fn names_fit_in_a_tool_name() {
        assert_eq!(IntegrationName::new(" my-weather2 ").unwrap().as_str(), "my-weather2");
        for bad in ["", "My", "a_b", "a b", "../x", "ñ", "a-name-that-is-far-too-long"] {
            assert!(IntegrationName::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn friday_goes_on_with_the_calendars_in_use_and_new_ones_wait_for_the_user() {
        let found = |id: &str, main, busy_only| FoundCalendar {
            id: id.into(),
            name: id.to_uppercase(),
            main,
            busy_only,
        };
        let mut google = Integration::new(Account::Google.integration());
        google.connect(Timestamp::parse("2027-01-01T00:00:00Z").unwrap());
        assert_eq!(google.chosen_calendars(), None);
        let in_use = HashSet::from(["class".to_string(), "boss".to_string()]);
        let first = [
            found("me", true, Some(false)),
            found("class", false, Some(false)),
            found("hidden", false, Some(false)),
            found("boss", false, Some(true)),
        ];
        google.see_calendars(&first, &in_use);
        assert_eq!(google.chosen_calendars().unwrap(), ["me", "class"]);

        google.choose_calendars(&["hidden".into()]).unwrap();
        google.see_calendars(
            &[
                found("me", true, None),
                found("hidden", false, None),
                found("new", false, None),
            ],
            &in_use,
        );
        assert_eq!(google.chosen_calendars().unwrap(), ["hidden"]);
        google.choose_calendars(&[]).unwrap();
        assert_eq!(google.chosen_calendars().unwrap(), Vec::<String>::new());
        assert!(google.choose_calendars(&["class".into()]).is_err(), "it's gone");

        google.see_calendars(&first, &in_use);
        assert!(google.choose_calendars(&["boss".into()]).is_err());
        google.disconnect();
        assert!(google.calendars.is_empty());
    }

    #[test]
    fn a_failure_keeps_the_connection_and_the_last_good_refresh() {
        let now = Timestamp::parse("2027-01-01T00:00:00Z").unwrap();
        let mut integration = Integration::new(IntegrationName::new("weather").unwrap());
        assert!(integration.refreshed(now).is_err());
        assert!(integration.failed("gone").is_err());
        integration.connect(now);
        integration.failed("gone").unwrap();
        assert_eq!(integration.state(), IntegrationState::Failing);
        assert_eq!(integration.last_refresh, Some(now));
        integration.refreshed(now).unwrap();
        assert_eq!(integration.state(), IntegrationState::Connected);
        integration.failed("gone").unwrap();
        integration.disconnect();
        assert_eq!(integration.state(), IntegrationState::Disconnected);
        assert_eq!(integration.problem, None);
    }
}
