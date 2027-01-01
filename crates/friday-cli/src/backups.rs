//! `backup` and `restore`. The passphrase goes from the keyboard to the keychain, or to the backup
//! that's being opened, and never to the daemon.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use friday_application::ports::{Clock, SecretStore, SystemClock};
use friday_domain::backups::Passphrase;
use friday_domain::settings::SettingsRepository;
use friday_infrastructure::backups::{Files, PASSPHRASE, restore};
use friday_infrastructure::secrets::Keychain;
use friday_infrastructure::settings::TomlSettings;
use friday_protocol::{BackupChanges, BackupStatus, Backups, ClientMessage, DaemonMessage};

use crate::args::BackupCommand;
use crate::link::{Link, Place, expect_ok, unexpected};
use crate::render::{dim, local_time, secret, visible};
use crate::settings::reload_credentials;

/// How long a daemon may take to put the backup in place and start again.
pub const PATIENCE: Duration = Duration::from_secs(30);

pub async fn backup(place: &Place, command: Option<BackupCommand>) -> Result<()> {
    let message = match command {
        None => ClientMessage::MakeBackup,
        Some(BackupCommand::List) => ClientMessage::GetBackups,
        Some(BackupCommand::On { folder, keep }) => ClientMessage::SetBackups(BackupChanges {
            nightly: Some(true),
            folder,
            keep,
        }),
        Some(BackupCommand::Off) => ClientMessage::SetBackups(BackupChanges {
            nightly: Some(false),
            ..Default::default()
        }),
        Some(BackupCommand::Passphrase) => return choose_passphrase(place).await,
    };
    let is_new = message == ClientMessage::MakeBackup;
    let mut link = Link::open(place).await?;
    match link.request(message).await? {
        DaemonMessage::Backups { backups } => {
            if is_new {
                println!("Backed up, and checked that it opens.");
            }
            print(&backups);
            Ok(())
        }
        other => unexpected(other),
    }
}

fn print(backups: &Backups) {
    println!(
        "{}",
        if backups.nightly {
            "Every night: on"
        } else {
            "Every night: off"
        }
    );
    match &backups.folder {
        Some(folder) => println!("Folder:      {folder}"),
        None => println!("Folder:      none yet; choose one with `friday backup on --folder PATH`"),
    }
    println!("Keeps:       the last {}", backups.keep);
    if !backups.has_passphrase {
        println!("Passphrase:  none yet; choose one with `friday backup passphrase`");
    }
    if let Some(problem) = &backups.problem {
        println!("The last try didn't work: {problem}");
    }
    for backup in &backups.items {
        let size = format!("{:.1} MB", backup.bytes as f64 / 1_000_000.0);
        println!("  {}  {size:>9}  {}", local_time(&backup.made_at), dim(&backup.name));
    }
    println!(
        "{}",
        dim("A backup has your chats, work, schedule, notes and settings. It doesn't have keys or sign-ins.")
    );
}

/// The line in `friday status`.
pub fn status_line(status: &BackupStatus) -> String {
    let last = match &status.made_at {
        Some(at) => format!("last on {}", local_time(at)),
        None => "none yet".into(),
    };
    match (&status.problem, status.nightly) {
        (Some(problem), _) => format!("Backups: {last}. The last try didn't work: {problem}"),
        (None, true) => format!("Backups: every night, {last}."),
        (None, false) => format!("Backups: off, {last}. Turn them on with `friday backup on`."),
    }
}

async fn choose_passphrase(place: &Place) -> Result<()> {
    println!("Your backups are encrypted with this passphrase, and nobody can bring it back.");
    println!("Keep it somewhere else too, such as in a password manager or on paper: if you lose this");
    println!("computer, you lose its keychain with it. Older backups keep the passphrase they were made with.");
    let first = secret("New passphrase (input hidden): ")?;
    let second = secret("The same again: ")?;
    let passphrase = Passphrase::chosen(&first, &second)?;
    Keychain::open().set(PASSPHRASE, passphrase.reveal())?;
    println!("Saved in the OS keychain.");
    reload_credentials(place, PASSPHRASE).await
}

pub async fn restore(place: &Place, given: &str) -> Result<()> {
    let settings = TomlSettings::locate(place.config.as_deref())?.load().await?;
    let file = restore::find(given, &settings.backup)?;
    if !file.exists() {
        bail!("there is no file {}", file.display());
    }
    // First, so that a daemon that can't be told is found out before anything is written.
    let daemon = Link::daemon(&place.socket).await?;
    let passphrase = Passphrase::typed(&secret("The backup's passphrase (input hidden): ")?)?;
    let opened = tokio::task::spawn_blocking(move || restore::open(&file, &passphrase)).await??;
    println!(
        "A backup from {}, with {}, {} and {}.",
        local_time(opened.made_at()),
        count(opened.counts.conversations, "conversation"),
        count(opened.counts.tasks, "task"),
        count(opened.counts.events, "event"),
    );
    if !opened.has_settings {
        println!("It has no settings that this Friday can use, so the current ones stay.");
    }
    println!("It takes the place of everything Friday has here now, which is moved aside and not deleted.");
    if visible("Type yes to restore it: ")? != "yes" {
        println!("Nothing changed.");
        return Ok(());
    }

    let files = Files::locate(place.config.as_deref())?;
    let aside = opened.stage(&files, SystemClock.now())?;
    match daemon {
        Some(mut daemon) => {
            if let Err(err) = expect_ok(&mut daemon, ClientMessage::ApplyRestore).await {
                restore::cancel(&files)?;
                return Err(err.context("nothing was restored"));
            }
            tokio::time::timeout(PATIENCE, until_restored(place, &files))
                .await
                .context("fridayd didn't come back; its log says why (docs/operations.md)")?;
        }
        None => {
            restore::finish(&files)?;
        }
    }
    println!("Restored. What was there before is in {}", aside.display());
    println!("On another computer, save your keys again with `friday auth set`, and sign in to your accounts.");
    println!("Writing the plan to Google Calendar is off until you turn it on again.");
    Ok(())
}

fn count(number: u32, what: &str) -> String {
    format!("{number} {what}{}", if number == 1 { "" } else { "s" })
}

pub async fn until_restored(place: &Place, files: &Files) {
    while restore::is_ready(files) || !matches!(Link::daemon(&place.socket).await, Ok(Some(_))) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
