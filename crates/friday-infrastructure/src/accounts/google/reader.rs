//! What Friday reads from Google: the events in the user's calendars ([`super::events`]), and mail when
//! it's asked for ([`super::mail`]).

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use friday_domain::integrations::Account;
use serde::Deserialize;
use serde_json::Value;

use super::events::{self, Calendars};
use super::mail::Mail;
use super::tools::Server;
use crate::accounts::items::MissingItem;
use crate::accounts::serve::{FIND_MAIL, IMPORT, LOOK_FOR, READ_MAIL, Reader, window};

#[derive(Deserialize)]
struct Credential {
    token: String,
    calendar: String,
    mail: String,
}

pub struct GoogleReader {
    calendars: Calendars,
    mail: Mail,
}

impl GoogleReader {
    pub fn new(credential: Value) -> Result<Self> {
        let credential: Credential =
            serde_json::from_value(credential).map_err(|_| anyhow!("started without a credential"))?;
        let server = |address: String, product: &'static str| Server {
            address,
            token: credential.token.clone(),
            product,
            purpose: Account::Google.into(),
        };
        Ok(Self {
            calendars: Calendars::new(server(credential.calendar, "Google Calendar")),
            mail: Mail::new(server(credential.mail, "Gmail")),
        })
    }
}

#[async_trait]
impl Reader for GoogleReader {
    /// None: calendars are copied to the schedule, and Friday's own tools read the mail.
    fn tools(&self) -> Vec<(&'static str, &'static str, Value)> {
        Vec::new()
    }

    async fn call(&self, tool: &str, input: &Value) -> Result<Value> {
        let text = |field: &str| input[field].as_str().unwrap_or_default();
        Ok(match tool {
            IMPORT => {
                let found = self.calendars.import(window(input)?, events::chosen(input)?);
                serde_json::to_value(found.await?)?
            }
            LOOK_FOR => {
                let missing: Vec<MissingItem> = serde_json::from_value(input["events"].clone())?;
                let calendars = events::chosen(input)?.unwrap_or_default();
                serde_json::to_value(self.calendars.look_for(&missing, &calendars).await?)?
            }
            FIND_MAIL => {
                let search = serde_json::from_value(input.clone())?;
                serde_json::to_value(self.mail.find(&search).await?)?
            }
            READ_MAIL => serde_json::to_value(self.mail.read(text("id")).await?)?,
            _ => bail!("there is no such tool"),
        })
    }
}
