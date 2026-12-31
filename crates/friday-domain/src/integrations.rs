//! **Integrations**: outside services Friday can read, such as a calendar or a course site.
//! Each runs as a separate program (an MCP server, docs/decisions/0009). The user connects
//! one on purpose: until then, being listed in the settings starts nothing.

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
    }
);

impl Account {
    /// Whether it can come with a mailbox.
    pub fn has_mail(self) -> bool {
        match self {
            Self::Google | Self::Outlook => true,
            Self::Moodle => false,
        }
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

#[derive(Debug, Clone, PartialEq)]
pub struct IntegrationRecord {
    pub name: IntegrationName,
    pub connected: bool,
    /// The last time it answered.
    pub last_refresh: Option<Timestamp>,
    /// What went wrong the last time, for the user.
    pub problem: Option<String>,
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
