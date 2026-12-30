//! API keys live in the OS keychain (macOS Keychain, Windows Credential Manager,
//! the Secret Service on Linux), never in config files.

use anyhow::{Context, Result};

const SERVICE: &str = "friday";

fn entry(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).context("could not open the OS keychain")
}

/// The secret saved for `account` (a provider name such as `claude`), if any.
pub fn get(account: &str) -> Result<Option<String>> {
    match entry(account)?.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err).context("could not read from the OS keychain"),
    }
}

pub fn set(account: &str, secret: &str) -> Result<()> {
    entry(account)?
        .set_password(secret)
        .context("could not write to the OS keychain")
}

/// Removes the secret for `account`. Returns whether there was one.
pub fn delete(account: &str) -> Result<bool> {
    match entry(account)?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(err) => Err(err).context("could not delete from the OS keychain"),
    }
}

/// Like [`get`], but a keychain that can't be reached (common on headless Linux)
/// counts as "no secret" instead of an error.
pub fn get_or_none(account: &str) -> Option<String> {
    get(account).unwrap_or_else(|err| {
        tracing::warn!("{err:#}");
        None
    })
}
