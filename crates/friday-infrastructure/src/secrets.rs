//! API keys live in the OS keychain (macOS Keychain, Windows Credential Manager,
//! the Secret Service on Linux), never in config files.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result};
use friday_application::ports::{KeySource, SecretStore};

/// The keychain's name for what belongs to Friday.
const SERVICE: &str = "friday";

pub struct Keychain {
    service: String,
}

impl Keychain {
    /// The user's keys, or a test instance's own when `FRIDAY_DATA_DIR` is set: it must not
    /// read, replace or remove the real ones.
    pub fn open() -> Self {
        Self {
            service: service(std::env::var_os("FRIDAY_DATA_DIR").as_deref()),
        }
    }

    fn entry(&self, account: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, account).context("could not open the OS keychain")
    }
}

fn service(data_dir: Option<&OsStr>) -> String {
    match data_dir {
        Some(dir) => format!("{SERVICE} test instance {}", dir.to_string_lossy()),
        None => SERVICE.into(),
    }
}

impl SecretStore for Keychain {
    fn get(&self, account: &str) -> Result<Option<String>> {
        match self.entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err).context("could not read from the OS keychain"),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<()> {
        self.entry(account)?
            .set_password(secret)
            .context("could not write to the OS keychain")
    }

    fn delete(&self, account: &str) -> Result<bool> {
        match self.entry(account)?.delete_credential() {
            Ok(()) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(err) => Err(err).context("could not delete from the OS keychain"),
        }
    }
}

pub fn from_environment(variable: Option<&str>) -> Option<String> {
    variable
        .and_then(|name| std::env::var(name).ok())
        .filter(|key| !key.trim().is_empty())
}

/// A service's key: from the environment variable its settings name, else from the keychain.
pub fn find_key(account: &str, variable: Option<&str>, secrets: &dyn SecretStore) -> (Option<String>, KeySource) {
    match from_environment(variable) {
        Some(key) => (Some(key), KeySource::Environment),
        None => match secrets.get_or_none(account) {
            Some(key) => (Some(key), KeySource::Keychain),
            None => (None, KeySource::None),
        },
    }
}

/// Keeps secrets in memory only, for tests.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, account: &str) -> Result<Option<String>> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(all.get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<()> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.insert(account.into(), secret.into());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<bool> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(all.remove(account).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_instances_have_keys_of_their_own() {
        assert_eq!(service(None), "friday"); // changing this would lose everyone's saved keys
        let one = service(Some(OsStr::new("/tmp/one")));
        assert_ne!(one, "friday");
        assert_ne!(one, service(Some(OsStr::new("/tmp/two"))));
    }
}
