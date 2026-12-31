//! **Backups**: encrypted copies of Friday's data that the user keeps somewhere else
//! (docs/decisions/0041-encrypted-backups.md).

use std::fmt;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::shared::Timestamp;

/// Whether to back up every night, where, and how many copies to keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupSettings {
    pub nightly: bool,
    /// Missing means the usual place: iCloud Drive on a Mac.
    pub folder: Option<String>,
    pub keep: u32,
    /// An environment variable with the passphrase, for computers without a keychain.
    pub passphrase_env: Option<String>,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            nightly: false,
            folder: None,
            keep: 14,
            passphrase_env: Some("FRIDAY_BACKUP_PASSPHRASE".into()),
        }
    }
}

/// An edit to the [`BackupSettings`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupChanges {
    pub nightly: Option<bool>,
    /// An empty one goes back to the usual place.
    pub folder: Option<String>,
    pub keep: Option<u32>,
}

impl BackupSettings {
    const MOST: u32 = 365;

    pub fn check(&self) -> Result<()> {
        if !(1..=Self::MOST).contains(&self.keep) {
            bail!("keep between 1 and {} backups", Self::MOST);
        }
        if let Some(folder) = &self.folder
            && !(folder.starts_with('/') || folder.starts_with("~/"))
        {
            bail!("write the whole path of the backup folder, such as ~/Documents/Friday");
        }
        Ok(())
    }

    pub fn edited(&self, changes: &BackupChanges) -> Result<Self> {
        let mut settings = self.clone();
        settings.nightly = changes.nightly.unwrap_or(settings.nightly);
        settings.keep = changes.keep.unwrap_or(settings.keep);
        if let Some(folder) = &changes.folder {
            let folder = folder.trim();
            settings.folder = (!folder.is_empty()).then(|| folder.to_string());
        }
        settings.check()?;
        Ok(settings)
    }
}

/// What a backup is encrypted with. Only the user knows it, and nothing brings it back.
#[derive(Clone, PartialEq, Eq)]
pub struct Passphrase(String);

impl Passphrase {
    const SHORTEST: usize = 12;

    /// A new one, typed twice: a typing mistake would only be found out when it's too late.
    pub fn chosen(first: &str, second: &str) -> Result<Self> {
        let passphrase = Self::typed(first)?;
        if passphrase.0 != second.trim() {
            bail!("the two aren't the same; type it again");
        }
        if passphrase.0.chars().count() < Self::SHORTEST {
            bail!(
                "use at least {} characters, such as four or five words that don't belong together",
                Self::SHORTEST
            );
        }
        Ok(passphrase)
    }

    /// One that was chosen before.
    pub fn typed(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            bail!("no passphrase was given");
        }
        Ok(Self(text.to_string()))
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

/// So that it can't end up in a log by accident.
impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(hidden)")
    }
}

/// The name of a backup's file: when it was made, and nothing about whose it is. Names in order are
/// also in order of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BackupName(Timestamp);

impl BackupName {
    const FORMAT: &str = "friday-%Y%m%dT%H%M%SZ.tar.age";

    pub fn new(made_at: Timestamp) -> Self {
        Self(made_at)
    }

    /// `None` for every file that isn't Friday's, down to the last letter.
    pub fn parse(file: &str) -> Option<Self> {
        let made_at = NaiveDateTime::parse_from_str(file, Self::FORMAT).ok()?.and_utc();
        let name = Self(Timestamp::new(made_at));
        (name.to_string() == file).then_some(name)
    }

    pub fn made_at(self) -> Timestamp {
        self.0
    }
}

impl fmt::Display for BackupName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.instant().format(Self::FORMAT))
    }
}

/// A backup in the user's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBackup {
    pub name: BackupName,
    pub bytes: u64,
}

/// Those that go once the newest `keep` are there.
pub fn outdated(mut names: Vec<BackupName>, keep: u32) -> Vec<BackupName> {
    names.sort_unstable_by(|a, b| b.cmp(a));
    names.split_off(names.len().min(keep.max(1) as usize))
}

/// How it went the last time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupRecord {
    /// The last night with a backup, as a local date.
    pub night: Option<NaiveDate>,
    pub made_at: Option<Timestamp>,
    /// Why the last try didn't work out.
    pub problem: Option<String>,
}

impl BackupRecord {
    /// Whether this night's is still to be made. Nights that the computer slept through aren't made up
    /// for: one backup now has everything.
    pub fn is_due(&self, night: NaiveDate) -> bool {
        self.night.is_none_or(|last| last < night)
    }

    pub fn succeeded(&mut self, night: NaiveDate, at: Timestamp) {
        *self = Self {
            night: Some(night),
            made_at: Some(at),
            problem: None,
        };
    }

    pub fn failed(&mut self, problem: String) {
        self.problem = Some(problem);
    }
}

#[async_trait]
pub trait BackupLog: Send + Sync {
    async fn load(&self) -> Result<BackupRecord>;
    async fn save(&self, record: &BackupRecord) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> BackupName {
        BackupName::new(Timestamp::parse(text).unwrap())
    }

    #[test]
    fn only_fridays_own_files_count_as_backups() {
        let made = name("2027-01-12T07:00:05Z");
        assert_eq!(made.to_string(), "friday-20270112T070005Z.tar.age");
        assert_eq!(BackupName::parse(&made.to_string()), Some(made));
        for other in [
            "friday-20270112T070005Z.tar.age.part",
            "friday-20270112T070005Z.tar.age ",
            "friday-20270112T070005Z copy.tar.age",
            "friday-20271312T070005Z.tar.age",
            "Friday-20270112T070005Z.tar.age",
            "friday-2027112T070005Z.tar.age",
            "thesis.docx",
            "",
        ] {
            assert_eq!(BackupName::parse(other), None, "{other}");
        }
    }

    #[test]
    fn the_newest_stay() {
        let days = ["2027-01-10T07:00:00Z", "2027-01-12T07:00:00Z", "2027-01-11T07:00:00Z"].map(name);
        assert_eq!(outdated(days.to_vec(), 2), [days[0]]);
        assert!(outdated(days.to_vec(), 3).is_empty());
        assert!(outdated(Vec::new(), 3).is_empty());
        // Whatever the settings say, the one just made stays.
        assert_eq!(outdated(days.to_vec(), 0), [days[2], days[0]]);
    }

    #[test]
    fn a_new_passphrase_is_typed_twice_and_never_shown() {
        let good = "seven lazy otters sing";
        let chosen = Passphrase::chosen(good, " seven lazy otters sing\n").unwrap();
        assert_eq!(chosen.reveal(), good);
        assert!(!format!("{chosen:?}").contains("otters"));
        assert!(Passphrase::chosen(good, "seven lazy otters sang").is_err());
        assert!(Passphrase::chosen("short", "short").is_err());
        assert!(Passphrase::typed("  ").is_err());
        // One from before the rules changed still opens its backup.
        assert!(Passphrase::typed("short").is_ok());
    }

    #[test]
    fn settings_are_checked() {
        let settings = BackupSettings::default();
        let edit = |folder: &str, keep| {
            settings.edited(&BackupChanges {
                nightly: Some(true),
                folder: Some(folder.into()),
                keep: Some(keep),
            })
        };
        assert_eq!(edit(" ~/Safe ", 3).unwrap().folder.as_deref(), Some("~/Safe"));
        assert_eq!(edit("", 3).unwrap().folder, None);
        assert!(edit("Safe", 3).is_err());
        assert!(edit("/safe", 0).is_err());
    }

    #[test]
    fn one_backup_a_night_is_enough() {
        let night = |day| NaiveDate::from_ymd_opt(2027, 1, day).unwrap();
        let mut record = BackupRecord::default();
        assert!(record.is_due(night(11)));
        record.failed("the folder is gone".into());
        assert!(record.is_due(night(11)));
        record.succeeded(night(11), Timestamp::parse("2027-01-12T07:00:00Z").unwrap());
        assert!(!record.is_due(night(11)) && record.problem.is_none());
        assert!(record.is_due(night(14)));
    }
}
