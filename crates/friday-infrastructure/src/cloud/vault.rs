//! The keys of the cloud copy. The records are encrypted with a random key; the passphrase, which is the
//! backups', only opens that key. So the slow step runs once for each copy and each new passphrase.

use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use friday_application::cloud::{CloudReader, CloudVault, Opened, Sealed};
use friday_application::ports::{KeySource, SecretStore};
use friday_domain::backups::Passphrase;
use friday_domain::cloud::{CopyId, Counts, DataKey, Head, Identity, Problem, ProblemKind, Record, RemoteCopy};
use friday_domain::settings::SettingsRepository;

use super::PASSPHRASE_TO_TAKE_OVER;
use super::seal::{self, Fingerprint, Sealer};
use crate::backups::PASSPHRASE;
use crate::secrets::find_key;
use crate::sqlite::cloud::content;

/// What the key is saved as in the keychain, with the id of its copy. Then nobody is asked for the
/// passphrase, and it doesn't have to be worked out again after each start.
const KEY: &str = "cloud-copy-key";

#[derive(Default)]
struct Known {
    passphrase: Option<(Passphrase, KeySource)>,
    key: Option<(CopyId, DataKey)>,
    /// What opened a copy last.
    opened_with: Option<Passphrase>,
}

pub struct Keys {
    secrets: Arc<dyn SecretStore>,
    settings: Arc<dyn SettingsRepository>,
    known: Mutex<Known>,
}

impl Keys {
    pub fn new(secrets: Arc<dyn SecretStore>, settings: Arc<dyn SettingsRepository>) -> Self {
        Self {
            secrets,
            settings,
            known: Mutex::default(),
        }
    }

    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn passphrase(&self) -> Result<Option<(Passphrase, KeySource)>> {
        if let Some(known) = self.known().passphrase.clone() {
            return Ok(Some(known));
        }
        let variable = self.settings.load().await?.backup.passphrase_env;
        let secrets = self.secrets.clone();
        // Reading it can block while macOS asks the user.
        let read = tokio::task::spawn_blocking(move || find_key(PASSPHRASE, variable.as_deref(), secrets.as_ref()));
        let (found, source) = read.await?;
        let found = found.and_then(|text| Passphrase::typed(&text).ok());
        let found = found.map(|passphrase| (passphrase, source));
        self.known().passphrase.clone_from(&found);
        Ok(found)
    }

    async fn expect_passphrase(&self) -> Result<Passphrase> {
        let missing = || {
            Problem::new(
                ProblemKind::Missing,
                "the passphrase isn't saved on this computer; run `friday backup passphrase`",
            )
        };
        let found = self.passphrase().await?;
        Ok(found.ok_or_else(missing)?.0)
    }

    /// What may open a copy that this computer doesn't write: first what the user typed for it.
    async fn candidates(&self) -> Result<Vec<Passphrase>> {
        let usual = self.passphrase().await?;
        if let Some((passphrase, KeySource::Environment)) = usual {
            return Ok(vec![passphrase]);
        }
        let secrets = self.secrets.clone();
        let typed = tokio::task::spawn_blocking(move || secrets.get(PASSPHRASE_TO_TAKE_OVER)).await??;
        let typed = typed.and_then(|text| Passphrase::typed(&text).ok());
        Ok(typed.into_iter().chain(usual.map(|(usual, _)| usual)).collect())
    }

    /// A passphrase from the environment means that there's no keychain to use.
    async fn has_keychain(&self) -> Result<bool> {
        let found = self.passphrase().await?;
        Ok(found.is_some_and(|(_, source)| source == KeySource::Keychain))
    }
}

fn as_saved(copy: CopyId, key: &DataKey) -> String {
    format!("{copy} {}", STANDARD.encode(key.reveal()))
}

/// The key, if it's the one of this copy.
fn saved(text: &str, copy: CopyId) -> Option<DataKey> {
    let (id, key) = text.split_once(' ')?;
    let bytes = STANDARD.decode(key).ok()?;
    (id == copy.to_string()).then_some(DataKey::new(bytes.try_into().ok()?))
}

#[async_trait]
impl CloudVault for Keys {
    async fn has_passphrase(&self) -> bool {
        self.passphrase().await.is_ok_and(|found| found.is_some())
    }

    async fn new_key(&self, copy: CopyId) -> Result<(DataKey, Vec<u8>, Vec<u8>)> {
        let passphrase = self.expect_passphrase().await?;
        let work = move || {
            let key = seal::new_key()?;
            let (wrapped, mark) = (seal::wrap(&key, &passphrase)?, Sealer::mark(&key, &passphrase));
            Ok::<_, anyhow::Error>((key, wrapped, mark))
        };
        let (key, wrapped, mark) = tokio::task::spawn_blocking(work).await??;
        self.keep(copy, &key).await?;
        Ok((key, wrapped, mark))
    }

    async fn keep(&self, copy: CopyId, key: &DataKey) -> Result<()> {
        if self.has_keychain().await? {
            let (secrets, text) = (self.secrets.clone(), as_saved(copy, key));
            tokio::task::spawn_blocking(move || secrets.set(KEY, &text)).await??;
        }
        self.known().key = Some((copy, key.clone()));
        Ok(())
    }

    async fn key(&self, identity: &Identity) -> Result<DataKey> {
        if let Some((copy, key)) = &self.known().key
            && *copy == identity.copy
        {
            return Ok(key.clone());
        }
        if self.has_keychain().await? {
            let secrets = self.secrets.clone();
            let found = tokio::task::spawn_blocking(move || secrets.get(KEY)).await??;
            if let Some(key) = found.and_then(|text| saved(&text, identity.copy)) {
                self.known().key = Some((identity.copy, key.clone()));
                return Ok(key);
            }
        }
        let (passphrase, wrapped) = (self.expect_passphrase().await?, identity.wrapped_key.clone());
        let key = tokio::task::spawn_blocking(move || seal::unwrap(&wrapped, &passphrase)).await??;
        self.keep(identity.copy, &key).await?;
        Ok(key)
    }

    async fn open(&self, copy: &RemoteCopy) -> Result<DataKey> {
        let mut last = None;
        for passphrase in self.candidates().await? {
            let (wrapped, tried) = (copy.wrapped_key.clone(), passphrase.clone());
            match tokio::task::spawn_blocking(move || seal::unwrap(&wrapped, &tried)).await? {
                Ok(key) => {
                    self.known().opened_with = Some(passphrase);
                    return Ok(key);
                }
                Err(err) => last = Some(err),
            }
        }
        // Without any, this says that it's missing.
        Err(match last {
            Some(err) => err,
            None => self
                .expect_passphrase()
                .await
                .map(drop)
                .err()
                .context("no passphrase")?,
        })
    }

    async fn adopt(&self, copy: &RemoteCopy, key: &DataKey) -> Result<Vec<u8>> {
        let opened_with = self.known().opened_with.clone();
        let passphrase = opened_with.context("the copy wasn't opened yet")?;
        let usual = self.passphrase().await?;
        if usual.is_none_or(|(usual, _)| usual != passphrase) {
            let (secrets, text) = (self.secrets.clone(), passphrase.reveal().to_string());
            tokio::task::spawn_blocking(move || secrets.set(PASSPHRASE, &text)).await??;
            self.known().passphrase = Some((passphrase.clone(), KeySource::Keychain));
        }
        if self.has_keychain().await? {
            let secrets = self.secrets.clone();
            tokio::task::spawn_blocking(move || secrets.delete(PASSPHRASE_TO_TAKE_OVER)).await??;
        }
        self.keep(copy.id, key).await?;
        Ok(Sealer::mark(key, &passphrase))
    }

    async fn rewrapped(&self, identity: &Identity, key: &DataKey) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
        let Some((passphrase, _)) = self.passphrase().await? else {
            return Ok(None);
        };
        let mark = Sealer::mark(key, &passphrase);
        if mark == identity.passphrase_mark {
            return Ok(None);
        }
        let key = key.clone();
        let wrapped = tokio::task::spawn_blocking(move || seal::wrap(&key, &passphrase)).await??;
        Ok(Some((wrapped, mark)))
    }

    fn forget(&self) {
        self.known().passphrase = None;
    }

    fn head(&self, key: &DataKey, copy: &RemoteCopy) -> Result<Option<Head>> {
        match &copy.head {
            Some(head) => {
                let sealer = Sealer::new(key, copy.id);
                Ok(Some(sealer.open_head(head, copy.number, copy.token)?))
            }
            None if copy.number == 0 => Ok(None),
            None => bail!("the cloud copy's description is missing"),
        }
    }

    fn hash(&self, record: &Record) -> Result<[u8; 32]> {
        content(record)
    }

    fn reader(&self, key: &DataKey, copy: CopyId) -> Box<dyn CloudReader> {
        let sealer = Sealer::new(key, copy);
        Box::new(Reader {
            fingerprint: sealer.fingerprint(),
            sealer,
            counts: Counts::new(),
            last: Vec::new(),
        })
    }
}

struct Reader {
    sealer: Sealer,
    fingerprint: Fingerprint,
    counts: Counts,
    last: Vec<u8>,
}

impl CloudReader for Reader {
    fn read(&mut self, page: &[Sealed]) -> Result<Vec<Opened>> {
        let mut records = Vec::with_capacity(page.len());
        for sealed in page {
            if sealed.name <= self.last {
                bail!("the cloud copy's records came in the wrong order");
            }
            self.last.clone_from(&sealed.name);
            let record = self.sealer.open(&sealed.name, sealed.number, &sealed.contents)?;
            let hash = seal::hash(&sealed.contents);
            self.fingerprint.add(&sealed.name, sealed.number, &hash);
            *self.counts.entry(record.kind.clone()).or_default() += 1;
            records.push(Opened {
                record,
                name: sealed.name.clone(),
                number: sealed.number,
                sealed: hash,
                bytes: sealed.contents.len() as u64,
            });
        }
        Ok(records)
    }

    fn finish(self: Box<Self>, head: &Head) -> Result<()> {
        // Every record was real, so some are missing, or are older than they should be.
        let is_whole = self.fingerprint.finish() == head.fingerprint && self.counts == head.counts;
        is_whole.then_some(()).context(
            "the cloud copy isn't what was sent: records are missing, or were replaced by older ones. Nothing here \
             was changed",
        )
    }
}

/// For a role that's made by hand: what the server needs to check a password, without the password.
pub fn verifier(password: &str) -> Result<String> {
    if !password.is_ascii() || password.chars().any(|c| !c.is_ascii_alphanumeric()) || password.len() < 16 {
        return Err(anyhow!(
            "choose at least 16 letters and digits, without other characters: it becomes part of an address"
        ));
    }
    Ok(postgres_protocol::password::scram_sha_256(password.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_key_belongs_to_one_copy() {
        let (copy, key) = (CopyId::new(), seal::new_key().unwrap());
        let text = as_saved(copy, &key);
        assert!(saved(&text, copy).unwrap() == key);
        assert!(saved(&text, CopyId::new()).is_none());
        assert!(saved("nonsense", copy).is_none());
    }

    #[test]
    fn the_script_gets_a_verifier_and_never_the_password() {
        let password = "abcdefghijKLMNOP1234";
        let verifier = verifier(password).unwrap();
        assert!(verifier.starts_with("SCRAM-SHA-256$4096:") && !verifier.contains(password));
        for bad in ["short", "with spaces and so on", "quote'quote'quote'"] {
            assert!(super::verifier(bad).is_err(), "{bad}");
        }
    }
}
