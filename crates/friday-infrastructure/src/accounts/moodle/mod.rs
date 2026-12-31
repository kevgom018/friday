//! Moodle, through the web service its mobile app uses
//! (docs/decisions/0025-moodle-sign-in.md).

mod client;
mod reader;
mod sign_in;

use anyhow::{Context, Result, bail};
use friday_domain::settings::MoodleSettings;
use serde_json::{Value, json};
use url::{Host, Url};

pub use reader::MoodleReader;
pub use sign_in::SignIn;

/// The address of a Moodle site, without a slash at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Site(String);

impl Site {
    /// Everything sent there includes the user's token, so it has to be encrypted, except to a
    /// site on this computer (a test).
    fn new(address: &str) -> Result<Self> {
        let address = address.trim().trim_end_matches('/');
        let url = Url::parse(address).with_context(|| format!("`{address}` isn't the address of a Moodle site"))?;
        let is_local = match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        };
        if url.scheme() != "https" && !(url.scheme() == "http" && is_local) {
            bail!("the Moodle address must start with https://");
        }
        if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() {
            bail!("the Moodle address must be the site's own, such as https://online.upr.edu");
        }
        Ok(Self(address.to_string()))
    }

    fn page(&self, path: &str) -> String {
        format!("{}/{path}", self.0)
    }
}

/// What the server gets from the daemon.
pub(super) fn credential(settings: &MoodleSettings, token: &str) -> Result<Value> {
    Ok(json!({ "site": Site::new(&settings.url)?.0, "token": token }))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn the_token_only_goes_to_encrypted_sites() {
        assert_eq!(
            Site::new("https://online.upr.edu/").unwrap().0,
            "https://online.upr.edu"
        );
        assert!(Site::new("http://127.0.0.1:9/moodle").is_ok());
        for bad in [
            "http://online.upr.edu",
            "http://localhost.evil.example",
            "online.upr.edu",
            "https://online.upr.edu/?next=x",
            "https://me@online.upr.edu",
        ] {
            assert!(Site::new(bad).is_err(), "{bad}");
        }
    }
}
