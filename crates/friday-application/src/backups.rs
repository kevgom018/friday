//! Use cases for backups: one every night, one whenever the user asks, and how that's going. The
//! rules are in `friday_domain::backups`. Restoring isn't here: it replaces the database that all of
//! this runs on, so it happens before Friday starts (`friday-infrastructure/src/backups/restore.rs`).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Local, NaiveDate, TimeDelta, Utc};
use friday_domain::backups::{
    BackupChanges, BackupLog, BackupName, BackupRecord, BackupSettings, StoredBackup, outdated,
};
use friday_domain::events::DomainEvent;
use friday_domain::planning::night_of;
use friday_domain::settings::{SettingsChanges, SettingsRepository};
use tokio::sync::{Mutex, Notify};
use tokio::time::sleep;

use crate::ports::{Clock, EventPublisher};
use crate::time::LOOK_AT_THE_CLOCK;

/// Right after starting there's enough to do.
const START: Duration = Duration::from_secs(5);
/// After one that failed, such as when the folder is on a disk that isn't there.
const RETRY: TimeDelta = TimeDelta::hours(1);

/// Makes backups and keeps them in the user's folder.
#[async_trait]
pub trait BackupVault: Send + Sync {
    /// Where they go, for the user. Fails if there's no usual place and none was chosen.
    fn folder(&self, settings: &BackupSettings) -> Result<String>;
    async fn has_passphrase(&self, settings: &BackupSettings) -> bool;
    /// The user saved another one.
    fn forget_passphrase(&self);
    /// Makes one and makes sure that it can be opened again. It's there whole or not at all, and
    /// nothing unencrypted is written on the way.
    async fn make(&self, settings: &BackupSettings, name: BackupName) -> Result<()>;
    /// Only Friday's own.
    async fn list(&self, settings: &BackupSettings) -> Result<Vec<StoredBackup>>;
    async fn delete(&self, settings: &BackupSettings, names: &[BackupName]) -> Result<()>;
}

/// How backups are going.
#[derive(Debug, Clone, PartialEq)]
pub struct BackupsView {
    pub settings: BackupSettings,
    pub folder: Option<String>,
    pub has_passphrase: bool,
    /// Newest first.
    pub stored: Vec<StoredBackup>,
    pub record: BackupRecord,
}

pub struct BackupService {
    vault: Arc<dyn BackupVault>,
    settings: Arc<dyn SettingsRepository>,
    log: Arc<dyn BackupLog>,
    events: Arc<dyn EventPublisher>,
    clock: Arc<dyn Clock>,
    one_at_a_time: Mutex<()>,
    /// The settings or the passphrase did.
    changed: Notify,
}

impl BackupService {
    pub fn new(
        vault: Arc<dyn BackupVault>,
        settings: Arc<dyn SettingsRepository>,
        log: Arc<dyn BackupLog>,
        events: Arc<dyn EventPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            vault,
            settings,
            log,
            events,
            clock,
            one_at_a_time: Mutex::default(),
            changed: Notify::new(),
        }
    }

    /// Without looking in the folder, which may take a while.
    pub async fn summary(&self) -> Result<(BackupSettings, BackupRecord)> {
        Ok((self.settings.load().await?.backup, self.log.load().await?))
    }

    pub async fn view(&self) -> Result<BackupsView> {
        let (settings, mut record) = self.summary().await?;
        let mut stored = self.vault.list(&settings).await.unwrap_or_else(|err| {
            // What went wrong with the last one says more.
            record.problem.get_or_insert(format!("{err:#}"));
            Vec::new()
        });
        stored.sort_unstable_by_key(|backup| std::cmp::Reverse(backup.name));
        Ok(BackupsView {
            folder: self.vault.folder(&settings).ok(),
            has_passphrase: self.vault.has_passphrase(&settings).await,
            stored,
            record,
            settings,
        })
    }

    pub async fn change(&self, changes: BackupChanges) -> Result<BackupsView> {
        let edited = self.settings.load().await?.backup.edited(&changes)?;
        if edited.nightly {
            self.vault.folder(&edited)?;
            if !self.vault.has_passphrase(&edited).await {
                bail!("choose a passphrase for the backups first");
            }
        }
        let changes = SettingsChanges {
            backup: changes,
            ..Default::default()
        };
        self.settings.edit(&changes).await?;
        self.events.publish(DomainEvent::BackupsChanged);
        self.changed.notify_one();
        self.view().await
    }

    pub fn passphrase_changed(&self) {
        self.vault.forget_passphrase();
        self.changed.notify_one();
    }

    /// Makes one now, and deletes those that are too many.
    pub async fn make(&self) -> Result<BackupsView> {
        let _one = self.one_at_a_time.lock().await;
        self.make_one().await?;
        self.view().await
    }

    async fn make_one(&self) -> Result<()> {
        let settings = self.settings.load().await?.backup;
        let now = self.clock.now();
        let made = self.vault.make(&settings, BackupName::new(now)).await;
        let mut record = self.log.load().await?;
        match &made {
            Ok(()) => record.succeeded(tonight(now.instant()), now),
            Err(err) => record.failed(format!("{err:#}")),
        }
        self.log.save(&record).await?;
        self.events.publish(DomainEvent::BackupsChanged);
        made?;
        // The new one is safe, so this isn't worth failing for.
        if let Err(err) = self.delete_outdated(&settings).await {
            tracing::warn!("couldn't delete old backups: {err:#}");
        }
        Ok(())
    }

    async fn delete_outdated(&self, settings: &BackupSettings) -> Result<()> {
        let stored = self.vault.list(settings).await?;
        let names = stored.iter().map(|backup| backup.name).collect();
        self.vault.delete(settings, &outdated(names, settings.keep)).await
    }

    /// Runs for as long as Friday does.
    pub async fn keep_backing_up(&self) {
        sleep(START).await;
        let mut not_before = DateTime::<Utc>::MIN_UTC;
        loop {
            let now = self.clock.now().instant();
            if now >= not_before
                && let Err(err) = self.make_if_due(now).await
            {
                tracing::warn!("couldn't make tonight's backup: {err:#}");
                not_before = now + RETRY;
            }
            tokio::select! {
                _ = sleep(LOOK_AT_THE_CLOCK) => {}
                _ = self.changed.notified() => not_before = DateTime::<Utc>::MIN_UTC,
            }
        }
    }

    async fn make_if_due(&self, now: DateTime<Utc>) -> Result<()> {
        let _one = self.one_at_a_time.lock().await;
        let (settings, record) = self.summary().await?;
        if settings.nightly && record.is_due(tonight(now)) {
            self.make_one().await?;
            tracing::info!("made tonight's backup");
        }
        Ok(())
    }
}

fn tonight(now: DateTime<Utc>) -> NaiveDate {
    night_of(now.with_timezone(&Local).naive_local())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use chrono::TimeZone;
    use friday_domain::Timestamp;
    use friday_domain::settings::Settings;

    use super::*;

    /// All the ports at once: a folder in memory.
    #[derive(Default)]
    struct Fake {
        settings: Mutex<Settings>,
        record: Mutex<BackupRecord>,
        stored: Mutex<Vec<BackupName>>,
        is_broken: Mutex<bool>,
        now: Mutex<DateTime<Utc>>,
        no_passphrase: bool,
    }

    #[async_trait]
    impl BackupVault for Fake {
        fn folder(&self, _: &BackupSettings) -> Result<String> {
            Ok("~/Safe".into())
        }
        async fn has_passphrase(&self, _: &BackupSettings) -> bool {
            !self.no_passphrase
        }
        fn forget_passphrase(&self) {}
        async fn make(&self, _: &BackupSettings, name: BackupName) -> Result<()> {
            if *self.is_broken.lock().unwrap() {
                bail!("the disk is gone");
            }
            self.stored.lock().unwrap().push(name);
            Ok(())
        }
        async fn list(&self, _: &BackupSettings) -> Result<Vec<StoredBackup>> {
            let names = self.stored.lock().unwrap().clone();
            Ok(names.into_iter().map(|name| StoredBackup { name, bytes: 1 }).collect())
        }
        async fn delete(&self, _: &BackupSettings, names: &[BackupName]) -> Result<()> {
            self.stored.lock().unwrap().retain(|name| !names.contains(name));
            Ok(())
        }
    }

    #[async_trait]
    impl BackupLog for Fake {
        async fn load(&self) -> Result<BackupRecord> {
            Ok(self.record.lock().unwrap().clone())
        }
        async fn save(&self, record: &BackupRecord) -> Result<()> {
            *self.record.lock().unwrap() = record.clone();
            Ok(())
        }
    }

    #[async_trait]
    impl SettingsRepository for Fake {
        async fn load(&self) -> Result<Settings> {
            Ok(self.settings.lock().unwrap().clone())
        }
        async fn edit(&self, changes: &SettingsChanges) -> Result<Settings> {
            let mut settings = self.settings.lock().unwrap();
            *settings = settings.edited(changes)?;
            Ok(settings.clone())
        }
        async fn create_example(&self) -> Result<bool> {
            Ok(false)
        }
        fn location(&self) -> String {
            String::new()
        }
        fn exists(&self) -> bool {
            true
        }
    }

    impl EventPublisher for Fake {
        fn publish(&self, _: DomainEvent) {}
    }

    impl Clock for Fake {
        fn now(&self) -> Timestamp {
            Timestamp::new(*self.now.lock().unwrap())
        }
    }

    fn at(day: u32, hour: u32) -> DateTime<Utc> {
        Local.with_ymd_and_hms(2027, 1, day, hour, 0, 0).unwrap().to_utc()
    }

    fn service(fake: Fake) -> (Arc<Fake>, BackupService) {
        let fake = Arc::new(fake);
        let service = BackupService::new(fake.clone(), fake.clone(), fake.clone(), fake.clone(), fake.clone());
        (fake, service)
    }

    const ON: BackupChanges = BackupChanges {
        nightly: Some(true),
        folder: None,
        keep: Some(2),
    };

    #[tokio::test]
    async fn one_a_night_and_the_oldest_go() {
        let (fake, service) = service(Fake::default());
        let go_to = async |day, hour| {
            *fake.now.lock().unwrap() = at(day, hour);
            let made = service.make_if_due(at(day, hour)).await;
            (made.is_ok(), fake.stored.lock().unwrap().len())
        };
        assert_eq!(go_to(11, 4).await, (true, 0), "it's off");
        service.change(ON).await.unwrap();
        assert_eq!(go_to(11, 4).await, (true, 1));
        assert_eq!(go_to(12, 2).await, (true, 1), "the night begins at three");
        assert_eq!(go_to(12, 9).await, (true, 2), "as soon as the computer wakes");
        assert_eq!(go_to(20, 9).await, (true, 2), "two are kept");
        let view = service.view().await.unwrap();
        assert_eq!(view.stored[0].name.made_at().instant(), at(20, 9));

        *fake.is_broken.lock().unwrap() = true;
        assert_eq!(go_to(21, 9).await, (false, 2), "a failed one costs no old one");
        let view = service.view().await.unwrap();
        assert_eq!(view.record.problem.as_deref(), Some("the disk is gone"));
        assert_eq!(view.record.made_at.unwrap().instant(), at(20, 9));
        *fake.is_broken.lock().unwrap() = false;
        assert_eq!(go_to(21, 10).await, (true, 2));
        assert_eq!(service.view().await.unwrap().record.problem, None);
    }

    #[tokio::test]
    async fn without_a_passphrase_it_cant_be_turned_on() {
        let (fake, service) = service(Fake {
            no_passphrase: true,
            ..Default::default()
        });
        let refused = service.change(ON).await.unwrap_err();
        assert!(refused.to_string().contains("passphrase"), "{refused}");
        assert!(!fake.settings.lock().unwrap().backup.nightly);
    }
}
