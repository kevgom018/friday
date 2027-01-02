//! What's inside a backup, and sealing and opening it.

use std::io::Read;

use age::DecryptError;
use age::secrecy::SecretString;
use anyhow::{Context, Result, anyhow, bail};
use friday_domain::Timestamp;
use friday_domain::backups::Passphrase;
use serde::{Deserialize, Serialize};

use super::Files;
use crate::sqlite::Database;
use crate::sqlite::backups::{Counts, inspect};

const FORMAT: u32 = 1;
const ABOUT: &str = "backup.json";
pub(super) const DATABASE: &str = "friday.db";
pub(crate) const NOTES: &str = "notes.md";
pub(crate) const SETTINGS: &str = "friday.toml";

/// How much work each guess at the passphrase takes: 2^18 rounds of scrypt, about a second and
/// 256 MB of memory. The `age` program uses the same.
const WORK: u8 = 18;
/// The most to accept, so that a file somebody made can't keep this computer busy for hours.
const MOST_WORK: u8 = 22;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct About {
    format: u32,
    made_at: String,
    /// The version of Friday that made it.
    friday: String,
}

/// Everything in a backup, in memory.
#[derive(Clone, PartialEq)]
pub struct Contents {
    about: About,
    pub(super) database: Vec<u8>,
    pub(super) notes: Option<Vec<u8>>,
    pub(super) settings: Option<Vec<u8>>,
}

/// `None` if there's no such file.
fn read(path: &std::path::Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("could not read {}", path.display())),
    }
}

impl Contents {
    pub fn gather(database: &Database, files: &Files, now: Timestamp) -> Result<Self> {
        Ok(Self {
            about: About {
                format: FORMAT,
                made_at: now.to_string(),
                friday: env!("CARGO_PKG_VERSION").into(),
            },
            database: database.snapshot().context("could not copy the database")?,
            notes: read(&files.data.join(NOTES))?,
            settings: read(&files.settings)?,
        })
    }

    fn pack(&self) -> Result<Vec<u8>> {
        let mut archive = tar::Builder::new(Vec::new());
        let about = serde_json::to_vec_pretty(&self.about)?;
        let files = [
            (ABOUT, Some(&about)),
            (DATABASE, Some(&self.database)),
            (NOTES, self.notes.as_ref()),
            (SETTINGS, self.settings.as_ref()),
        ];
        for (name, bytes) in files {
            let Some(bytes) = bytes else { continue };
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o600);
            header.set_cksum();
            archive.append_data(&mut header, name, bytes.as_slice())?;
        }
        Ok(archive.into_inner()?)
    }

    /// Takes only the files that belong there, by name, and writes none of them anywhere.
    fn unpack(archive: &[u8]) -> Result<Self> {
        let (mut about, mut database, mut notes, mut settings) = (None, None, None, None);
        for entry in tar::Archive::new(archive).entries()? {
            let mut entry = entry?;
            let place = match entry.path()?.to_str() {
                Some(ABOUT) => &mut about,
                Some(DATABASE) => &mut database,
                Some(NOTES) => &mut notes,
                Some(SETTINGS) => &mut settings,
                _ => continue,
            };
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            *place = Some(bytes);
        }
        let about: About = serde_json::from_slice(&about.context("it isn't one of Friday's backups")?)
            .context("it isn't one of Friday's backups")?;
        if about.format > FORMAT {
            bail!("it was made by a newer Friday ({}); update Friday first", about.friday);
        }
        Ok(Self {
            about,
            database: database.context("it holds no database")?,
            notes,
            settings,
        })
    }

    pub fn seal(&self, passphrase: &Passphrase) -> Result<Vec<u8>> {
        let mut recipient = age::scrypt::Recipient::new(secret(passphrase));
        recipient.set_work_factor(WORK);
        age::encrypt(&recipient, &self.pack()?).context("could not encrypt the backup")
    }

    /// Decrypts a backup and checks it's whole: `age` notices any change to the file.
    pub fn open(sealed: &[u8], passphrase: &Passphrase) -> Result<Self> {
        let mut identity = age::scrypt::Identity::new(secret(passphrase));
        identity.set_max_work_factor(MOST_WORK);
        let archive = age::decrypt(&identity, sealed).map_err(|err| match err {
            DecryptError::InvalidHeader | DecryptError::UnknownFormat => anyhow!("this isn't one of Friday's backups"),
            DecryptError::ExcessiveWork { .. } => {
                anyhow!("this isn't one of Friday's backups: opening it takes too long")
            }
            DecryptError::Io(_) => anyhow!("the file is damaged or not all there"),
            _ => anyhow!("that isn't its passphrase, or the file is damaged"),
        })?;
        Self::unpack(&archive)
    }

    pub fn made_at(&self) -> &str {
        &self.about.made_at
    }

    /// Checks that this Friday can use the database, and says what's in it.
    pub fn inspect(&self) -> Result<Counts> {
        inspect(&self.database)
    }
}

fn secret(passphrase: &Passphrase) -> SecretString {
    SecretString::from(passphrase.reveal().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents() -> Contents {
        Contents {
            about: About {
                format: FORMAT,
                made_at: "2027-01-12T07:00:00Z".into(),
                friday: "0.1.0".into(),
            },
            database: Database::open_in_memory().unwrap().snapshot().unwrap(),
            notes: Some(b"- buy milk".to_vec()),
            settings: None,
        }
    }

    #[test]
    fn only_the_passphrase_opens_it_and_any_change_is_noticed() {
        let passphrase = Passphrase::typed("seven lazy otters sing").unwrap();
        let contents = contents();
        let sealed = contents.seal(&passphrase).unwrap();
        assert!(Contents::open(&sealed, &passphrase).unwrap() == contents);
        let why = |sealed: &[u8], passphrase: &str| {
            let opened = Contents::open(sealed, &Passphrase::typed(passphrase).unwrap());
            opened.err().unwrap().to_string()
        };
        assert!(why(&sealed, "seven lazy otters sang").contains("passphrase"));
        let mut changed = sealed.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(why(&changed, passphrase.reveal()).contains("damaged"));
        assert!(why(&sealed[..sealed.len() - 5000], passphrase.reveal()).contains("damaged"));
        assert!(why(b"hello", passphrase.reveal()).contains("isn't one of Friday's"));
        // Somebody else's age file, with the same passphrase.
        let mut recipient = age::scrypt::Recipient::new(secret(&passphrase));
        recipient.set_work_factor(2);
        let other = age::encrypt(&recipient, b"hello").unwrap();
        assert!(Contents::open(&other, &passphrase).is_err());
    }

    #[test]
    fn newer_formats_are_refused() {
        let mut contents = contents();
        contents.about.format = FORMAT + 1;
        let refused = Contents::unpack(&contents.pack().unwrap()).err().unwrap();
        assert!(refused.to_string().contains("newer Friday"), "{refused}");
    }
}
