//! API keys live in the OS keychain (macOS Keychain, Windows Credential Manager,
//! the Secret Service on Linux), never in config files.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::{Context, Result, bail};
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
            Err(err) if is_refusal(&err) => Err(Refused(account.into()).into()),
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

/// The user didn't let Friday read a key when macOS asked.
#[derive(Debug, Clone)]
struct Refused(String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "macOS wasn't allowed to give Friday the key `{}`; restart fridayd and choose Always Allow",
            self.0
        )
    }
}

impl std::error::Error for Refused {}

#[cfg(target_os = "macos")]
fn is_refusal(err: &keyring::Error) -> bool {
    /// errSecUserCanceled and errSecAuthFailed: Deny, or a wrong password too often.
    const REFUSALS: [i32; 2] = [-128, -25293];
    let keyring::Error::PlatformFailure(err) = err else {
        return false;
    };
    err.downcast_ref::<security_framework::base::Error>()
        .is_some_and(|err| REFUSALS.contains(&err.code()))
}

#[cfg(not(target_os = "macos"))]
fn is_refusal(_: &keyring::Error) -> bool {
    false
}

/// Reads each secret once, and keeps it in memory until it changes. Otherwise somebody who chose Allow instead
/// of Always Allow would be asked each time that Friday renews a sign-in, which is every hour. For the same
/// reason it keeps a refusal. It doesn't keep that there is no secret, or that the keychain didn't work: looking
/// again asks nobody, and the next time there may be one.
pub struct KeptSecrets<S> {
    store: S,
    kept: Mutex<Kept>,
    /// Held while reading, so that two who want the same secret ask for it once. Apart from `kept`, because a read
    /// lasts for as long as the user takes to answer, and nothing else may wait for that.
    reading: Mutex<()>,
}

#[derive(Default)]
struct Kept {
    known: HashMap<String, Result<String, Refused>>,
    /// Goes up with each change, so that a read from before it isn't kept.
    changes: u64,
}

impl<S: SecretStore> KeptSecrets<S> {
    pub fn new(store: S) -> Self {
        Self {
            store,
            kept: Mutex::default(),
            reading: Mutex::default(),
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn known(&self, account: &str) -> Option<Result<Option<String>>> {
        let known = self.kept().known.get(account).cloned()?;
        Some(known.map(Some).map_err(Into::into))
    }
}

impl<S: SecretStore> SecretStore for KeptSecrets<S> {
    fn get(&self, account: &str) -> Result<Option<String>> {
        if let Some(known) = self.known(account) {
            return known;
        }
        let _reading = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        // Whoever was reading may have wanted the same one.
        if let Some(known) = self.known(account) {
            return known;
        }
        let before = self.kept().changes;
        let read = self.store.get(account);
        let keep = match &read {
            Ok(Some(secret)) => Some(Ok(secret.clone())),
            Ok(None) => None,
            Err(err) => err.downcast_ref::<Refused>().cloned().map(Err),
        };
        let mut kept = self.kept();
        if let Some(keep) = keep
            && kept.changes == before
        {
            kept.known.insert(account.into(), keep);
        }
        read
    }

    fn set(&self, account: &str, secret: &str) -> Result<()> {
        let result = self.store.set(account, secret);
        let mut kept = self.kept();
        kept.changes += 1;
        match &result {
            Ok(()) => kept.known.insert(account.into(), Ok(secret.into())),
            Err(_) => kept.known.remove(account),
        };
        result
    }

    fn delete(&self, account: &str) -> Result<bool> {
        let result = self.store.delete(account);
        self.changed(Some(account));
        result
    }

    fn changed(&self, account: Option<&str>) {
        let mut kept = self.kept();
        kept.changes += 1;
        match account {
            Some(account) => drop(kept.known.remove(account)),
            None => kept.known.clear(),
        }
    }
}

/// Saves a key that the user typed, if it can be what it's for.
pub fn save_key(store: &dyn SecretStore, name: &str, typed: &str) -> Result<()> {
    let key = typed.trim();
    if key.is_empty() {
        bail!("no key entered");
    }
    if name == crate::cloud::CONNECTION {
        crate::cloud::server::parse(key)?;
    }
    store.set(name, key)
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
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;

    #[test]
    fn a_connection_that_cant_work_isnt_saved() {
        let secrets = MemorySecrets::default();
        save_key(&secrets, "gemini", " abc ").unwrap();
        assert_eq!(secrets.get("gemini").unwrap(), Some("abc".into()));
        assert!(save_key(&secrets, "gemini", " ").is_err());
        assert!(save_key(&secrets, "supabase", "postgresql://postgres.x:secret@host/postgres").is_err());
        assert_eq!(secrets.get("supabase").unwrap(), None);
    }

    #[test]
    fn test_instances_have_keys_of_their_own() {
        assert_eq!(service(None), "friday"); // changing this would lose everyone's saved keys
        let one = service(Some(OsStr::new("/tmp/one")));
        assert_ne!(one, "friday");
        assert_ne!(one, service(Some(OsStr::new("/tmp/two"))));
    }

    /// Counts how often it's read, and refuses if it's told to.
    #[derive(Default)]
    struct Counting {
        secrets: MemorySecrets,
        reads: AtomicUsize,
        refuses: AtomicBool,
    }

    /// The test keeps one end and the store the other.
    struct Shared(Arc<Counting>);

    impl SecretStore for Shared {
        fn get(&self, account: &str) -> Result<Option<String>> {
            self.0.reads.fetch_add(1, Ordering::SeqCst);
            if self.0.refuses.load(Ordering::SeqCst) {
                return Err(Refused(account.into()).into());
            }
            self.0.secrets.get(account)
        }

        fn set(&self, account: &str, secret: &str) -> Result<()> {
            self.0.secrets.set(account, secret)
        }

        fn delete(&self, account: &str) -> Result<bool> {
            self.0.secrets.delete(account)
        }
    }

    fn kept() -> (Arc<Counting>, KeptSecrets<Shared>) {
        let store = Arc::new(Counting::default());
        store.secrets.set("google", "one").unwrap();
        store.secrets.set("gemini", "key").unwrap();
        (store.clone(), KeptSecrets::new(Shared(store)))
    }

    fn reads(store: &Counting) -> usize {
        store.reads.swap(0, Ordering::SeqCst)
    }

    #[test]
    fn a_secret_is_read_once_until_it_changes() {
        let (store, secrets) = kept();
        let google = || secrets.get("google").unwrap();
        assert_eq!((google(), google()), (Some("one".into()), Some("one".into())));
        secrets.get("gemini").unwrap();
        assert_eq!(reads(&store), 2);
        // Friday renewed it herself, so she knows it.
        secrets.set("google", "two").unwrap();
        assert_eq!((google(), reads(&store)), (Some("two".into()), 0));
        // Another program did, and says which one.
        store.secrets.set("google", "three").unwrap();
        secrets.changed(Some("google"));
        secrets.get("gemini").unwrap();
        assert_eq!((google(), reads(&store)), (Some("three".into()), 1));
        secrets.changed(None);
        secrets.get("gemini").unwrap();
        assert_eq!((google(), reads(&store)), (Some("three".into()), 2));
        assert!(secrets.delete("google").unwrap());
        assert_eq!(google(), None);
    }

    #[test]
    fn a_refusal_is_kept_but_a_missing_secret_is_looked_for_again() {
        let (store, secrets) = kept();
        assert_eq!(secrets.get("tavily").unwrap(), None);
        store.secrets.set("tavily", "new").unwrap();
        assert_eq!(secrets.get("tavily").unwrap(), Some("new".into()));
        reads(&store);
        store.refuses.store(true, Ordering::SeqCst);
        for _ in 0..2 {
            assert!(format!("{:#}", secrets.get("google").unwrap_err()).contains("Always Allow"));
        }
        assert_eq!(reads(&store), 1);
        store.refuses.store(false, Ordering::SeqCst);
        secrets.changed(Some("google"));
        assert_eq!(secrets.get("google").unwrap(), Some("one".into()));
    }

    /// Answers only when it's told to, as macOS does while it waits for the user.
    struct Slow {
        asked: Sender<()>,
        answer: Mutex<Receiver<&'static str>>,
    }

    impl SecretStore for Slow {
        fn get(&self, _: &str) -> Result<Option<String>> {
            self.asked.send(())?;
            Ok(Some(self.answer.lock().unwrap().recv()?.into()))
        }

        fn set(&self, _: &str, _: &str) -> Result<()> {
            Ok(())
        }

        fn delete(&self, _: &str) -> Result<bool> {
            Ok(true)
        }
    }

    #[test]
    fn a_change_while_macos_asks_waits_for_nobody_and_wins() {
        let (asked, was_asked) = channel();
        let (answer, answers) = channel();
        let secrets = KeptSecrets::new(Slow {
            asked,
            answer: Mutex::new(answers),
        });
        std::thread::scope(|scope| {
            let old = scope.spawn(|| secrets.get("google").unwrap());
            was_asked.recv().unwrap();
            secrets.set("google", "new").unwrap();
            answer.send("old").unwrap();
            assert_eq!(old.join().unwrap(), Some("old".into()));
        });
        assert_eq!(secrets.get("google").unwrap(), Some("new".into()));
    }
}
