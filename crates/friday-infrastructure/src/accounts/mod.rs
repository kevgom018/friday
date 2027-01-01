//! Friday's own servers for the user's accounts. Each runs in a process of its own (a hidden
//! mode of `fridayd`), like any other integration, and can only read
//! (docs/decisions/0009-integrations-as-mcp-servers.md).
//!
//! The keychain is read by the daemon alone. It hands a server what it needs to sign in as the
//! first line of its input: never as an argument, a variable or a file, which other programs
//! could see.

mod api;
pub mod google;
mod items;
pub mod mac_mail;
pub mod moodle;
pub mod oauth;
pub mod outlook;
mod serve;

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use friday_application::ports::SecretStore;
use friday_domain::integrations::Account;
use friday_domain::settings::{Settings, SettingsRepository};
use serde_json::Value;
use url::{Host, Url};

use crate::launch;
use crate::secrets::find_key;
use oauth::{OAuthClient, SavedSignIn, Service};

pub use items::{FoundMailItem, Items, MailItem, MailSearch, MissingItem, WhereaboutsItem};
pub use serve::{CREDENTIAL, FIND_MAIL, IMPORT, LOOK_FOR, MAIL_ACCOUNTS, READ_MAIL, run};

/// The hidden `fridayd` command that serves an account.
pub const SERVE: &str = "serve-account";

/// What the user signs in for. Each has a place of its own in the keychain, so a program that
/// only reads never holds what could write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Reading an account.
    Read(Account),
    /// Writing the plan to the user's own calendar.
    CopyPlan,
}

impl From<Account> for Purpose {
    fn from(account: Account) -> Self {
        Self::Read(account)
    }
}

impl Purpose {
    /// Its name in the keychain.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read(account) => account.as_str(),
            Self::CopyPlan => "google-plan",
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "google-plan" => Ok(Self::CopyPlan),
            account => Account::parse(account).map(Self::Read),
        }
    }
}

impl std::fmt::Display for Purpose {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What a server needs to sign in.
pub struct Credential {
    pub value: Value,
    /// When the server has to get a new one. By the clock on the wall, which goes on while the
    /// computer sleeps.
    pub expires: Option<DateTime<Utc>>,
    /// Whether it can read mail too.
    pub has_mail: bool,
}

/// How to sign in to the user's accounts.
pub struct Accounts {
    secrets: Arc<dyn SecretStore>,
    settings: Arc<dyn SettingsRepository>,
    /// Where `fridayd` is, if not in the usual places.
    program: Option<PathBuf>,
}

impl Accounts {
    pub fn new(secrets: Arc<dyn SecretStore>, settings: Arc<dyn SettingsRepository>) -> Self {
        Self {
            secrets,
            settings,
            program: None,
        }
    }

    #[cfg(test)]
    pub fn served_by(mut self, program: PathBuf) -> Self {
        self.program = Some(program);
        self
    }

    pub fn program(&self) -> Result<PathBuf> {
        match &self.program {
            Some(program) => Ok(program.clone()),
            None => launch::fridayd().context("could not find `fridayd`; install it with scripts/install.sh"),
        }
    }

    /// What its server needs. Waits for as long as the user takes to let Friday read the
    /// keychain.
    pub async fn credential(&self, account: Account) -> Result<Credential> {
        if account == Account::Mail {
            return self.mail_app(None).await;
        }
        let settings = self.settings.load().await?;
        let Some(saved) = self.saved(account.into(), &settings).await? else {
            bail!("Friday isn't signed in to it; {}", how_to_sign_in(account));
        };
        match account {
            Account::Mail => bail!("Mail signs in by itself"),
            Account::Moodle => Ok(Credential {
                value: moodle::credential(&settings.moodle, &saved)?,
                expires: None,
                has_mail: false,
            }),
            Account::Google => {
                let saved = SavedSignIn::parse(&saved, account)?;
                let access = self.access(&google::service(&settings.google)?, saved).await?;
                Ok(Credential {
                    value: google::credential(&settings.google, &access)?,
                    expires: Some(access.expires),
                    has_mail: true,
                })
            }
            Account::Outlook => match outlook::Saved::parse(&saved)? {
                outlook::Saved::Link { calendar_link } => Ok(Credential {
                    value: outlook::link_credential(&settings.outlook, &calendar_link)?,
                    expires: None,
                    has_mail: false,
                }),
                outlook::Saved::SignIn(saved) => {
                    let access = self.access(&outlook::service(&settings.outlook)?, saved).await?;
                    Ok(Credential {
                        value: outlook::credential(&settings.outlook, &access)?,
                        expires: Some(access.expires),
                        has_mail: true,
                    })
                }
            },
        }
    }

    /// For the Mail app, which does the signing in itself: only which of its accounts to read. Without one, its server
    /// can just list them.
    pub async fn mail_app(&self, account: Option<&str>) -> Result<Credential> {
        let settings = self.settings.load().await?;
        Ok(Credential {
            value: mac_mail::credential(&settings.mail, account)?,
            expires: None,
            has_mail: account.is_some(),
        })
    }

    pub async fn offers(&self, account: Account) -> bool {
        match account {
            Account::Mail => match self.settings.load().await {
                Ok(settings) => mac_mail::is_here(&settings.mail),
                // A mistake in the settings is reported elsewhere.
                Err(_) => cfg!(target_os = "macos"),
            },
            _ => true,
        }
    }

    /// What signing in left in the keychain, or in the variable that the settings name.
    async fn saved(&self, purpose: Purpose, settings: &Settings) -> Result<Option<String>> {
        let variable = variable(purpose, settings).map(str::to_string);
        let secrets = self.secrets.clone();
        let find = move || find_key(purpose.as_str(), variable.as_deref(), secrets.as_ref()).0;
        Ok(tokio::task::spawn_blocking(find).await?)
    }

    /// Gets an access token, and keeps the refresh token if the service gave a new one.
    async fn access(&self, service: &Service, mut saved: SavedSignIn) -> Result<oauth::Access> {
        let access = oauth::access(service, &saved).await?;
        if let Some(new) = &access.new_refresh_token
            // Whoever set the variable keeps it, and it comes before the keychain.
            && !self.is_from_environment(service.purpose).await?
        {
            saved.refresh_token = new.clone();
            let (secrets, purpose) = (self.secrets.clone(), service.purpose);
            let kept = tokio::task::spawn_blocking(move || saved.save(secrets.as_ref(), purpose)).await?;
            // The old one usually works for a while longer.
            if let Err(err) = kept {
                tracing::warn!("couldn't keep the new sign-in of `{purpose}`: {err:#}");
            }
        }
        Ok(access)
    }

    pub async fn sign_out(&self, account: Account) -> Result<()> {
        if account == Account::Mail {
            // There's nothing in the keychain. What macOS allowed, the user takes back in its settings.
            return Ok(());
        }
        self.revoke(account).await;
        self.forget(account.into()).await
    }

    async fn forget(&self, purpose: Purpose) -> Result<()> {
        let secrets = self.secrets.clone();
        let deleted = tokio::task::spawn_blocking(move || secrets.delete(purpose.as_str())).await?;
        match deleted {
            Ok(_) => Ok(()),
            // Then the keychain may not even work here (a server without a desktop).
            Err(err) if self.is_from_environment(purpose).await? => {
                tracing::warn!("{err:#}");
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    /// Asks the service to forget Friday, if it can. Forgetting the sign-in here matters more, so
    /// a failure is only logged.
    async fn revoke(&self, account: Account) {
        let revoked = async {
            let settings = self.settings.load().await?;
            let saved = self.saved(account.into(), &settings).await?;
            match (account, saved) {
                (Account::Google, Some(saved)) => {
                    let saved = SavedSignIn::parse(&saved, account)?;
                    google::revoke(&settings.google, &saved.refresh_token).await
                }
                // The others have no way to do it for what Friday has.
                (Account::Google | Account::Moodle | Account::Outlook | Account::Mail, _) => Ok(()),
            }
        };
        if let Err(err) = revoked.await {
            tracing::warn!("`{account}`: {err:#}");
        }
    }

    async fn is_from_environment(&self, purpose: Purpose) -> Result<bool> {
        let settings = self.settings.load().await?;
        Ok(variable(purpose, &settings).is_some_and(|name| std::env::var_os(name).is_some()))
    }
}

fn variable(purpose: Purpose, settings: &Settings) -> Option<&str> {
    match purpose {
        Purpose::CopyPlan => settings.google.plan_sign_in_env.as_deref(),
        Purpose::Read(Account::Moodle) => settings.moodle.token_env.as_deref(),
        Purpose::Read(Account::Google) => settings.google.sign_in_env.as_deref(),
        Purpose::Read(Account::Outlook) => settings.outlook.sign_in_env.as_deref(),
        Purpose::Read(Account::Mail) => None,
    }
}

/// For `test_server`. The user's sign-in is sent there, so a setting mustn't be able to point it
/// anywhere else.
fn on_this_computer(server: &str) -> Result<&str> {
    let url = Url::parse(server).with_context(|| format!("`{server}` isn't an address"))?;
    let is_local = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    };
    if !is_local {
        bail!("`test_server` is only for tests, and must be on this computer");
    }
    Ok(server.trim_end_matches('/'))
}

/// Both alphabets, with or without the signs at the end.
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let (mut held, mut bits) = (0u32, 0);
    for c in text.trim_end_matches('=').bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        held = held << 6 | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
            held &= (1 << bits) - 1;
        }
    }
    Some(bytes)
}

/// Starts a sign-in that the user does in the browser. Moodle has a way of its own
/// ([`moodle::SignIn`]).
pub async fn begin_sign_in(purpose: Purpose, settings: &Settings, client: OAuthClient) -> Result<oauth::SignIn> {
    match purpose {
        Purpose::Read(Account::Google) => google::sign_in(&settings.google, client).await,
        Purpose::CopyPlan => google::sign_in_to_write(&settings.google, client).await,
        Purpose::Read(Account::Outlook) => outlook::sign_in(&settings.outlook, client).await,
        Purpose::Read(Account::Moodle | Account::Mail) => bail!("{purpose} doesn't sign in this way"),
    }
}

/// Ends a message about a sign-in that's missing or no longer good.
fn how_to_sign_in(purpose: impl Into<Purpose>) -> String {
    match purpose.into() {
        Purpose::Read(account) => {
            format!("sign in with `friday integrations connect {account}`, or in the app's Settings → Connections")
        }
        Purpose::CopyPlan => "sign in with `friday plan calendar on`, or in the app's Settings → Connections".into(),
    }
}
