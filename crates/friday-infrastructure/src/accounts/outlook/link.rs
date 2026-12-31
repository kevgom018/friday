//! The calendar, from the link that Outlook on the web gives when one is published. Whoever has
//! the link can read the calendar, so it's kept and handled like a password.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use friday_application::imports;
use friday_domain::integrations::Account;
use friday_domain::work::ImportWindow;
use reqwest::StatusCode;
use reqwest::redirect::Policy;
use serde_json::Value;
use url::Url;

use super::file;
use crate::accounts::items::Items;
use crate::accounts::serve::{IMPORT, Reader, window};
use crate::accounts::{api, how_to_sign_in, on_this_computer};

/// Where Outlook publishes calendars.
const HOSTS: &[&str] = &[
    "outlook.office365.com",
    "outlook.office.com",
    "outlook.cloud.microsoft",
    "outlook.live.com",
];
const LARGEST_CALENDAR: usize = 20 * 1024 * 1024;
const MOST_REDIRECTS: usize = 3;

pub struct CalendarLink(Url);

fn is_outlook(url: &Url) -> bool {
    url.scheme() == "https" && url.port().is_none() && url.host_str().is_some_and(|host| HOSTS.contains(&host))
}

impl CalendarLink {
    /// No message quotes it. `test_server` is for Friday's own tests.
    pub fn parse(pasted: &str, test_server: Option<&str>) -> Result<Self> {
        let pasted = pasted.trim();
        // The same address, for programs that subscribe to calendars.
        let address = match pasted.strip_prefix("webcal://") {
            Some(rest) => format!("https://{rest}"),
            None => pasted.to_string(),
        };
        let url = Url::parse(&address)
            .ok()
            .context("that isn't a link; copy the ICS one that Outlook on the web shows when you publish a calendar")?;
        let is_test = match test_server {
            Some(server) => address.starts_with(&format!("{}/", on_this_computer(server)?)),
            None => false,
        };
        if !is_test && !is_outlook(&url) {
            bail!("that link isn't from Outlook; it should start with https://outlook.office365.com/");
        }
        if !url.path().ends_with(".ics") {
            bail!("that's not the link to the calendar's file; copy the one called ICS, which ends in .ics");
        }
        Ok(Self(url))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

pub struct LinkReader {
    http: reqwest::Client,
    link: CalendarLink,
}

impl LinkReader {
    pub fn new(link: CalendarLink) -> Result<Self> {
        let within_outlook = Policy::custom(|attempt| {
            if attempt.previous().len() > MOST_REDIRECTS || !is_outlook(attempt.url()) {
                attempt.stop()
            } else {
                attempt.follow()
            }
        });
        let http = api::http().redirect(within_outlook).build()?;
        Ok(Self { http, link })
    }

    async fn import(&self, window: ImportWindow) -> Result<Items> {
        let request = self.http.get(self.link.0.clone());
        let (status, body) = api::answer(request, "Outlook", LARGEST_CALENDAR).await?;
        match status {
            StatusCode::OK => {}
            StatusCode::TOO_MANY_REQUESTS => return Err(api::too_often("Outlook")),
            status if status.is_server_error() => {
                bail!("Outlook isn't working right now ({status}); Friday will try again later")
            }
            // Among them redirects to elsewhere, such as a sign-in page.
            _ => bail!(
                "your calendar isn't published at that link any more; publish it again in Outlook on the web, \
                 and {}",
                how_to_sign_in(Account::Outlook)
            ),
        }
        let days = imports::days(window)?;
        let found = file::read(&String::from_utf8_lossy(&body), days.start()..days.end())?;
        Ok(Items {
            events: found.events,
            events_complete: found.complete,
            ..Items::default()
        })
    }
}

#[async_trait]
impl Reader for LinkReader {
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)> {
        Vec::new()
    }

    async fn call(&self, tool: &str, input: &Value) -> Result<Value> {
        match tool {
            IMPORT => Ok(serde_json::to_value(self.import(window(input)?).await?)?),
            _ => bail!("there is no such tool"),
        }
    }
}
