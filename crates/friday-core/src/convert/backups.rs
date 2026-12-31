//! Backups, between the wire format and the domain model.

use friday_application::backups::BackupsView;
use friday_domain::backups::{self as domain, BackupRecord, BackupSettings, StoredBackup};
use friday_protocol::{Backup, BackupChanges, BackupStatus, Backups, DaemonMessage};

pub fn reply(view: BackupsView) -> DaemonMessage {
    DaemonMessage::Backups {
        backups: Backups {
            nightly: view.settings.nightly,
            is_chosen: view.settings.folder.is_some(),
            keep: view.settings.keep,
            folder: view.folder,
            has_passphrase: view.has_passphrase,
            made_at: view.record.made_at.map(|at| at.to_string()),
            problem: view.record.problem,
            items: view.stored.iter().map(backup).collect(),
        },
    }
}

fn backup(stored: &StoredBackup) -> Backup {
    Backup {
        name: stored.name.to_string(),
        made_at: stored.name.made_at().to_string(),
        bytes: stored.bytes,
    }
}

pub fn status((settings, record): (BackupSettings, BackupRecord)) -> BackupStatus {
    BackupStatus {
        nightly: settings.nightly,
        made_at: record.made_at.map(|at| at.to_string()),
        problem: record.problem,
    }
}

pub fn changes(wire: BackupChanges) -> domain::BackupChanges {
    domain::BackupChanges {
        nightly: wire.nightly,
        folder: wire.folder,
        keep: wire.keep,
    }
}
