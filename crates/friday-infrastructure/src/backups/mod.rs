//! Backups as files: a `tar` archive, encrypted with `age` under the user's passphrase, in a folder of
//! theirs. Both are common formats, so a backup can be opened without Friday:
//! `age --decrypt FILE | tar -x`.

mod archive;
pub mod restore;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use directories::BaseDirs;
use friday_application::backups::BackupVault;
use friday_application::ports::SecretStore;
use friday_domain::backups::{BackupName, BackupSettings, Passphrase, StoredBackup};

use crate::sqlite::Database;
use crate::{files, secrets};

pub use archive::Contents;
pub(crate) use archive::{NOTES, SETTINGS};

/// What the passphrase is saved as in the keychain.
pub const PASSPHRASE: &str = "backup-passphrase";

/// Where Friday's own files are.
#[derive(Debug, Clone)]
pub struct Files {
    pub data: PathBuf,
    /// `friday.toml`, wherever it is.
    pub settings: PathBuf,
}

/// The folder to use. Never the user's own for a test instance, which has a data folder of its own.
pub fn folder(settings: &BackupSettings) -> Result<PathBuf> {
    let home = || {
        Ok::<_, anyhow::Error>(
            BaseDirs::new()
                .context("could not find your home directory")?
                .home_dir()
                .to_path_buf(),
        )
    };
    if let Some(chosen) = &settings.folder {
        return Ok(match chosen.strip_prefix("~/") {
            Some(rest) => home()?.join(rest),
            None => chosen.into(),
        });
    }
    if let Some(data) = std::env::var_os("FRIDAY_DATA_DIR") {
        return Ok(PathBuf::from(data).join("backups"));
    }
    if cfg!(target_os = "macos") {
        return Ok(home()?.join("Library/Mobile Documents/com~apple~CloudDocs/Friday"));
    }
    bail!("choose a folder for the backups first")
}

/// Says what the user can do about it.
fn explain(err: std::io::Error, folder: &Path) -> anyhow::Error {
    let place = folder.display();
    match err.kind() {
        ErrorKind::PermissionDenied if cfg!(target_os = "macos") => anyhow!(
            "macOS doesn't let Friday into {place}; allow `fridayd` in System Settings → Privacy & Security → Files \
             & Folders, or choose another folder ({err})"
        ),
        ErrorKind::PermissionDenied => anyhow!("Friday may not write to {place}; choose another folder ({err})"),
        ErrorKind::StorageFull => anyhow!("there's no room left in {place}"),
        _ => anyhow!(err).context(format!("couldn't use the backup folder {place}")),
    }
}

/// Makes the folder itself, but none above it: a disk that isn't connected or an iCloud Drive that's
/// off should be noticed, not made up.
fn ready(folder: &Path) -> Result<()> {
    if folder.is_dir() {
        return Ok(());
    }
    match std::fs::create_dir(folder) {
        Err(err) if err.kind() == ErrorKind::NotFound => bail!(
            "{} isn't there; is the disk connected, or iCloud Drive turned on?",
            folder.parent().unwrap_or(folder).display()
        ),
        Err(err) => Err(explain(err, folder)),
        Ok(()) => Ok(()),
    }
}

/// Backups in a folder.
pub struct FolderVault {
    database: Arc<Database>,
    files: Files,
    secrets: Arc<dyn SecretStore>,
    /// Kept once it's known, or macOS could ask about the keychain in the middle of the night.
    passphrase: Arc<Mutex<Option<Passphrase>>>,
}

impl FolderVault {
    pub fn new(database: Arc<Database>, files: Files, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            database,
            files,
            secrets,
            passphrase: Arc::default(),
        }
    }

    async fn passphrase(&self, settings: &BackupSettings) -> Option<Passphrase> {
        let (kept, secrets) = (self.passphrase.clone(), self.secrets.clone());
        let variable = settings.passphrase_env.clone();
        // Reading it can block while macOS asks the user.
        let read = move || {
            let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
            if kept.is_none() {
                let (found, _) = secrets::find_key(PASSPHRASE, variable.as_deref(), secrets.as_ref());
                *kept = found.and_then(|text| Passphrase::typed(&text).ok());
            }
            kept.clone()
        };
        tokio::task::spawn_blocking(read).await.ok().flatten()
    }
}

/// Writes the backup under another name first, reads it back, and only then gives it its own.
fn store(folder: &Path, name: BackupName, contents: &Contents, passphrase: &Passphrase) -> Result<()> {
    ready(folder)?;
    let sealed = contents.seal(passphrase)?;
    let (draft, file) = (folder.join(format!("{name}.part")), folder.join(name.to_string()));
    let _ = std::fs::remove_file(&draft);
    let write = || {
        files::write_private(&draft, &sealed).map_err(|err| explain(err, folder))?;
        let written = std::fs::read(&draft).map_err(|err| explain(err, folder))?;
        let opened = Contents::open(&written, passphrase).context("the new backup can't be opened again")?;
        if opened != *contents {
            bail!("the new backup isn't what was written");
        }
        std::fs::rename(&draft, &file).map_err(|err| explain(err, folder))
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&draft);
    }
    result?;
    // Some shared folders can't do this, and the backup is there already.
    let _ = files::sync_folder(folder);
    Ok(())
}

/// What's left of one that was interrupted, such as by a power cut.
fn is_draft(file: &str) -> bool {
    file.strip_suffix(".part").and_then(BackupName::parse).is_some()
}

fn stored(folder: &Path) -> Result<Vec<StoredBackup>> {
    let entries = match std::fs::read_dir(folder) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(|err| explain(err, folder))?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|err| explain(err, folder))?;
        if let Some(name) = entry.file_name().to_str().and_then(BackupName::parse) {
            // Following a link could lead anywhere.
            let about = entry.metadata().map_err(|err| explain(err, folder))?;
            if about.is_file() {
                found.push(StoredBackup {
                    name,
                    bytes: about.len(),
                });
            }
        }
    }
    Ok(found)
}

#[async_trait]
impl BackupVault for FolderVault {
    fn folder(&self, settings: &BackupSettings) -> Result<String> {
        Ok(folder(settings)?.display().to_string())
    }

    async fn has_passphrase(&self, settings: &BackupSettings) -> bool {
        self.passphrase(settings).await.is_some()
    }

    fn forget_passphrase(&self) {
        *self.passphrase.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    async fn make(&self, settings: &BackupSettings, name: BackupName) -> Result<()> {
        let folder = folder(settings)?;
        let passphrase = self.passphrase(settings).await;
        let passphrase =
            passphrase.context("no passphrase is saved for the backups; run `friday backup passphrase`")?;
        let (database, files) = (self.database.clone(), self.files.clone());
        tokio::task::spawn_blocking(move || {
            let contents = Contents::gather(&database, &files, name.made_at())?;
            store(&folder, name, &contents, &passphrase)
        })
        .await?
    }

    async fn list(&self, settings: &BackupSettings) -> Result<Vec<StoredBackup>> {
        let folder = folder(settings)?;
        tokio::task::spawn_blocking(move || stored(&folder)).await?
    }

    async fn delete(&self, settings: &BackupSettings, names: &[BackupName]) -> Result<()> {
        let folder = folder(settings)?;
        for name in names {
            std::fs::remove_file(folder.join(name.to_string())).map_err(|err| explain(err, &folder))?;
        }
        for entry in std::fs::read_dir(&folder)
            .map_err(|err| explain(err, &folder))?
            .flatten()
        {
            if entry.file_name().to_str().is_some_and(is_draft) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use friday_domain::Timestamp;

    use super::*;
    use crate::secrets::MemorySecrets;

    fn name(text: &str) -> BackupName {
        BackupName::new(Timestamp::parse(text).unwrap())
    }

    #[tokio::test]
    async fn a_folder_only_ever_has_whole_encrypted_backups_and_other_files_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.md"), "- buy milk").unwrap();
        let secrets = Arc::new(MemorySecrets::default());
        let vault = FolderVault::new(
            Arc::new(Database::open_in_memory().unwrap()),
            Files {
                data: dir.path().into(),
                settings: dir.path().join("friday.toml"),
            },
            secrets.clone(),
        );
        let safe = dir.path().join("safe");
        let settings = BackupSettings {
            folder: Some(safe.display().to_string()),
            passphrase_env: None,
            ..Default::default()
        };
        let (first, second) = (name("2027-01-11T07:00:00Z"), name("2027-01-12T07:00:00Z"));
        let refused = vault.make(&settings, first).await.unwrap_err();
        assert!(refused.to_string().contains("friday backup passphrase"), "{refused}");
        assert!(!safe.exists());

        secrets.set(PASSPHRASE, "seven lazy otters sing").unwrap();
        vault.make(&settings, first).await.unwrap();
        let mine = safe.join("friday-copy.tar.age");
        std::fs::write(&mine, "x").unwrap();
        std::fs::write(safe.join("friday-20270101T070000Z.tar.age.part"), "half").unwrap();
        vault.make(&settings, second).await.unwrap();
        vault.delete(&settings, &[first]).await.unwrap();
        let left = vault.list(&settings).await.unwrap();
        assert_eq!(left.iter().map(|backup| backup.name).collect::<Vec<_>>(), [second]);
        assert_eq!(
            std::fs::read_dir(&safe).unwrap().count(),
            2,
            "that one, and the user's file"
        );

        let bytes = std::fs::read(safe.join(second.to_string())).unwrap();
        assert!(!bytes.windows(4).any(|window| window == b"milk" || window == b"SQLi"));
        let typed = |text| Passphrase::typed(text).unwrap();
        assert!(Contents::open(&bytes, &typed("seven lazy otters sing")).is_ok());

        let gone = BackupSettings {
            folder: Some(dir.path().join("no/disk").display().to_string()),
            ..settings
        };
        let refused = vault.make(&gone, first).await.unwrap_err();
        assert!(refused.to_string().contains("isn't there"), "{refused}");
    }
}
