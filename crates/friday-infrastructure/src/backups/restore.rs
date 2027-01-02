//! Putting a backup in place of what Friday has now.
//!
//! The database can't be replaced while Friday uses it. So a client opens the backup, shows the user
//! what's in it and, once they said yes, puts the files ready in the data folder. The next Friday to
//! start moves them in, before she opens anything ([`finish`]). What was there is moved aside and
//! never deleted. Every step can be interrupted and done again.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use friday_domain::Timestamp;
use friday_domain::backups::{BackupName, BackupSettings, Passphrase};
use friday_domain::settings::SettingsRepository;
use serde::{Deserialize, Serialize};

use super::archive::{DATABASE, NOTES, SETTINGS};
use super::{Contents, Files, folder};
use crate::settings::{self, TomlSettings};
use crate::sqlite::Database;
use crate::sqlite::backups::{Counts, has_cloud_copy};
use crate::{files, paths};

const READY: &str = "ready.json";

/// What put the files ready, which names the folder for what was there before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    Restore,
    /// This computer takes over from the cloud copy (`sqlite/arrival.rs`).
    TakeOver,
}

impl Cause {
    fn prefix(self) -> &'static str {
        match self {
            Self::Restore => "before-restore-",
            Self::TakeOver => "before-takeover-",
        }
    }
}

/// The last file to be written, and the last to go.
#[derive(Serialize, Deserialize)]
struct Ready {
    /// Where what's there now goes.
    aside: String,
}

/// A backup that was opened and checked. It's only in memory: nothing is written until the user says
/// yes.
pub struct Opened {
    contents: Contents,
    pub counts: Counts,
    /// Whether it has settings that this Friday understands. Otherwise the current ones stay.
    pub has_settings: bool,
}

impl Files {
    /// Those of the Friday that this program would run.
    pub fn locate(config: Option<&Path>) -> Result<Self> {
        Ok(Self {
            data: paths::data_dir()?,
            settings: TomlSettings::locate(config)?.location().into(),
        })
    }
}

/// The file that the user means: a path, or the name of one in the backup folder.
pub fn find(given: &str, settings: &BackupSettings) -> Result<PathBuf> {
    if BackupName::parse(given).is_some() {
        let stored = folder(settings)?.join(given);
        if stored.exists() || !Path::new(given).exists() {
            return Ok(stored);
        }
    }
    Ok(given.into())
}

pub fn open(file: &Path, passphrase: &Passphrase) -> Result<Opened> {
    let sealed = std::fs::read(file).with_context(|| format!("could not read {}", file.display()))?;
    let mut contents = Contents::open(&sealed, passphrase)?;
    let counts = contents.inspect()?;
    let understood = contents.settings.as_ref().is_some_and(|bytes| {
        let text = std::str::from_utf8(bytes).ok();
        text.is_some_and(|text| settings::parse(text).is_ok())
    });
    if !understood {
        contents.settings = None;
    }
    Ok(Opened {
        contents,
        counts,
        has_settings: understood,
    })
}

impl Opened {
    pub fn made_at(&self) -> &str {
        self.contents.made_at()
    }

    /// Puts it ready for [`finish`]. Returns the folder that what's there now will be moved to.
    pub fn stage(&self, files: &Files, now: Timestamp) -> Result<PathBuf> {
        let stage = begin(files)?;
        let write = || -> Result<PathBuf> {
            files::write_private(&stage.join(DATABASE), &self.contents.database)?;
            for (name, bytes) in [(NOTES, &self.contents.notes), (SETTINGS, &self.contents.settings)] {
                if let Some(bytes) = bytes {
                    files::write_private(&stage.join(name), bytes)?;
                }
            }
            make_ready(files, Cause::Restore, now)
        };
        write().or_else(|err| {
            cancel(files)?;
            Err(err.context("could not get the backup ready"))
        })
    }
}

/// An empty folder for what [`finish`] is to move in. Whatever was in it goes.
pub(crate) fn begin(files: &Files) -> Result<PathBuf> {
    let stage = stage(files);
    cancel(files)?;
    std::fs::create_dir_all(&files.data)?;
    std::fs::create_dir(&stage).with_context(|| format!("could not create {}", stage.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(stage)
}

/// The last step: from now on, [`finish`] moves it in. Returns the folder that what's there now goes to.
pub(crate) fn make_ready(files: &Files, cause: Cause, now: Timestamp) -> Result<PathBuf> {
    let aside = format!("{}{}", cause.prefix(), now.instant().format("%Y%m%dT%H%M%SZ"));
    let ready = serde_json::to_vec(&Ready { aside: aside.clone() })?;
    let stage = stage(files);
    files::write_private(&stage.join(READY), &ready)?;
    files::sync_folder(&stage)?;
    Ok(files.data.join(aside))
}

fn stage(files: &Files) -> PathBuf {
    files.data.join("restoring")
}

pub fn is_ready(files: &Files) -> bool {
    stage(files).join(READY).exists()
}

/// Takes back [`Opened::stage`].
pub fn cancel(files: &Files) -> Result<()> {
    let stage = stage(files);
    if stage.exists() {
        std::fs::remove_dir_all(&stage).with_context(|| format!("could not remove {}", stage.display()))?;
    }
    Ok(())
}

/// Moves a backup that was put ready in, if there's one, and what was there aside. Only for a moment
/// when nothing has the database open. Returns where the old files are.
pub fn finish(files: &Files) -> Result<Option<PathBuf>> {
    let stage = stage(files);
    if !is_ready(files) {
        // Half of one, from a client that was stopped. It holds what's in the database.
        if stage.exists() {
            cancel(files)?;
        }
        return Ok(None);
    }
    let ready: Ready = serde_json::from_slice(&std::fs::read(stage.join(READY))?).context("the restore isn't whole")?;
    let is_ours = [Cause::Restore, Cause::TakeOver]
        .iter()
        .any(|cause| ready.aside.starts_with(cause.prefix()));
    if ready.aside.contains(['/', '\\']) || !is_ours {
        bail!("the restore in {} isn't one of Friday's", stage.display());
    }
    let aside = files.data.join(&ready.aside);
    std::fs::create_dir_all(&aside)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&aside, std::fs::Permissions::from_mode(0o700))?;
    }
    // A file that's still in `stage` hasn't been moved in, so whatever has its name is the old one.
    if stage.join(DATABASE).exists() {
        // SQLite keeps its latest changes in the other two. They belong to the old database, and would
        // ruin the new one.
        for name in [DATABASE, "friday.db-wal", "friday.db-shm"] {
            put_aside(&files.data.join(name), &aside.join(name))?;
        }
        std::fs::rename(stage.join(DATABASE), files.data.join(DATABASE))?;
    }
    if stage.join(NOTES).exists() {
        put_aside(&files.data.join(NOTES), &aside.join(NOTES))?;
        std::fs::rename(stage.join(NOTES), files.data.join(NOTES))?;
    }
    if stage.join(SETTINGS).exists() {
        // It may be somewhere else, or a link to somewhere else, so it's written and not moved.
        let old = aside.join(SETTINGS);
        if files.settings.exists() && !old.exists() {
            std::fs::copy(&files.settings, &old)?;
        }
        let text = std::fs::read_to_string(stage.join(SETTINGS))?;
        // The backup may be from another computer, and has no devices.
        let text = settings::without_remote_access(&text)?;
        TomlSettings::locate(Some(&files.settings))?.replace(&text)?;
    }
    let old = aside.join(DATABASE);
    if old.exists() && has_cloud_copy(&old)? {
        Database::open(&files.data.join(DATABASE))?.ask_about_cloud()?;
    }
    files::sync_folder(&files.data)?;
    cancel(files)?;
    tracing::info!(
        "new records are in place; what was there before is in {}",
        aside.display()
    );
    Ok(Some(aside))
}

fn put_aside(file: &Path, to: &Path) -> Result<()> {
    if file.exists() {
        std::fs::rename(file, to).with_context(|| format!("could not move {} aside", file.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(database: &Path, title: &str) {
        drop(Database::open(database).unwrap());
        let conn = rusqlite::Connection::open(database).unwrap();
        let sql =
            "INSERT INTO conversations (id, title, source, created_at, updated_at) VALUES (?1, ?1, 'cli', '', '')";
        conn.execute(sql, [title]).unwrap();
    }

    fn titles(database: &Path) -> Vec<String> {
        let conn = rusqlite::Connection::open(database).unwrap();
        let mut found = conn.prepare("SELECT title FROM conversations").unwrap();
        let found = found.query_map([], |row| row.get(0)).unwrap();
        found.collect::<rusqlite::Result<_>>().unwrap()
    }

    /// A Friday with one chat, notes and settings, and a backup of another.
    fn scene() -> (tempfile::TempDir, Files, Opened) {
        let dir = tempfile::tempdir().unwrap();
        let there = dir.path().join("there.db");
        write(&there, "from the backup");
        let there = Files {
            data: dir.path().join("elsewhere"),
            settings: dir.path().join("theirs.toml"),
        };
        std::fs::write(&there.settings, "[assistant]\nname = \"Restored\"\n").unwrap();
        std::fs::create_dir(&there.data).unwrap();
        std::fs::write(there.data.join(NOTES), "old notes").unwrap();
        let database = Database::open(&dir.path().join("there.db")).unwrap();
        let now = Timestamp::parse("2027-01-12T07:00:00Z").unwrap();
        let passphrase = Passphrase::typed("seven lazy otters sing").unwrap();
        let sealed = Contents::gather(&database, &there, now)
            .unwrap()
            .seal(&passphrase)
            .unwrap();
        let file = dir.path().join("backup");
        std::fs::write(&file, sealed).unwrap();
        let opened = open(&file, &passphrase).unwrap();

        let here = Files {
            data: dir.path().join("data"),
            settings: dir.path().join("mine.toml"),
        };
        std::fs::create_dir(&here.data).unwrap();
        write(&here.data.join(DATABASE), "from before");
        std::fs::write(here.data.join(NOTES), "new notes").unwrap();
        std::fs::write(&here.settings, "[assistant]\nname = \"Current\"\n").unwrap();
        (dir, here, opened)
    }

    fn check(files: &Files, aside: &Path) {
        assert_eq!(titles(&files.data.join(DATABASE)), ["from the backup"]);
        assert_eq!(titles(&aside.join(DATABASE)), ["from before"]);
        let text = |path: PathBuf| std::fs::read_to_string(path).unwrap();
        assert_eq!(text(files.data.join(NOTES)), "old notes");
        assert_eq!(text(aside.join(NOTES)), "new notes");
        assert!(text(files.settings.clone()).contains("Restored"));
        assert!(text(aside.join(SETTINGS)).contains("Current"));
        assert!(!stage(files).exists());
        assert!(finish(files).unwrap().is_none(), "only once");
    }

    #[test]
    fn a_backup_takes_the_place_of_what_was_there_which_is_kept() {
        let (_dir, files, opened) = scene();
        assert_eq!(opened.counts.conversations, 1);
        assert!(opened.has_settings);
        // The user hasn't said yes.
        assert!(finish(&files).unwrap().is_none());
        assert_eq!(titles(&files.data.join(DATABASE)), ["from before"]);

        let aside = opened
            .stage(&files, Timestamp::parse("2027-01-13T07:00:00Z").unwrap())
            .unwrap();
        assert_eq!(titles(&files.data.join(DATABASE)), ["from before"]);
        assert_eq!(finish(&files).unwrap().as_ref(), Some(&aside));
        check(&files, &aside);
    }

    #[test]
    fn one_that_was_interrupted_is_finished_the_next_time() {
        let now = Timestamp::parse("2027-01-13T07:00:00Z").unwrap();
        // How far it got: nothing moved, the old database aside, and the new one in.
        for step in 0..3 {
            let (_dir, files, opened) = scene();
            let aside = opened.stage(&files, now).unwrap();
            std::fs::create_dir(&aside).unwrap();
            if step > 0 {
                std::fs::rename(files.data.join(DATABASE), aside.join(DATABASE)).unwrap();
            }
            if step > 1 {
                std::fs::rename(stage(&files).join(DATABASE), files.data.join(DATABASE)).unwrap();
            }
            finish(&files).unwrap();
            check(&files, &aside);
        }
        // One whose files weren't all written yet doesn't count.
        let (_dir, files, opened) = scene();
        opened.stage(&files, now).unwrap();
        std::fs::remove_file(stage(&files).join(READY)).unwrap();
        assert!(finish(&files).unwrap().is_none());
        assert_eq!(titles(&files.data.join(DATABASE)), ["from before"]);
        assert!(!stage(&files).exists());
    }

    /// The backup is from before the copy was turned on, and says that it's off.
    #[test]
    fn a_backup_restored_over_a_friday_with_a_cloud_copy_asks_first() {
        for (before, after) in [("off", "off"), ("on", "asks"), ("asks", "asks"), ("taken", "asks")] {
            let (_dir, files, opened) = scene();
            let database = files.data.join(DATABASE);
            let conn = rusqlite::Connection::open(&database).unwrap();
            conn.execute("UPDATE cloud_copy SET state = ?1", [before]).unwrap();
            drop(conn);
            opened
                .stage(&files, Timestamp::parse("2027-01-13T07:00:00Z").unwrap())
                .unwrap();
            finish(&files).unwrap();
            assert_eq!(titles(&database), ["from the backup"]);
            let conn = rusqlite::Connection::open(&database).unwrap();
            let state: String = conn
                .query_row("SELECT state FROM cloud_copy", [], |row| row.get(0))
                .unwrap();
            assert_eq!(state, after, "it was {before}");
        }
    }

    #[test]
    fn settings_that_cant_be_read_stay_as_they_are() {
        let (_dir, files, mut opened) = scene();
        opened.contents.settings = None;
        let aside = opened
            .stage(&files, Timestamp::parse("2027-01-13T07:00:00Z").unwrap())
            .unwrap();
        finish(&files).unwrap();
        assert!(std::fs::read_to_string(&files.settings).unwrap().contains("Current"));
        assert!(!aside.join(SETTINGS).exists());
    }
}
