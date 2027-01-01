//! What the interface can call (`../src/tauri.ts`). A Tauri *command* is a Rust function that
//! TypeScript calls by name; a `Channel` sends it more than one answer.

use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::Context;
use friday_application::ports::{Clock, SecretStore, SystemClock};
use friday_domain::backups::Passphrase;
use friday_domain::integrations::Account;
use friday_domain::settings::SettingsRepository;
use friday_infrastructure::accounts::oauth::OAuthClient;
use friday_infrastructure::accounts::{self, Purpose, moodle, outlook};
use friday_infrastructure::backups::restore::{self, Opened};
use friday_infrastructure::backups::{Files, PASSPHRASE};
use friday_infrastructure::cloud::PASSPHRASE_TO_TAKE_OVER;
use friday_infrastructure::launch::{self, Launch};
use friday_infrastructure::secrets::{self, Keychain};
use friday_infrastructure::settings::TomlSettings;
use friday_protocol::{ClientMessage, DaemonMessage, Event};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::oneshot;

use crate::daemon::{Daemon, Failure};

#[tauri::command]
pub async fn request(daemon: State<'_, Daemon>, message: ClientMessage) -> Result<DaemonMessage, Failure> {
    daemon.request(message).await
}

#[tauri::command]
pub async fn chat(
    daemon: State<'_, Daemon>,
    message: ClientMessage,
    on_message: Channel<DaemonMessage>,
) -> Result<(), Failure> {
    // Sending fails only when the page is gone; the turn goes on without it.
    daemon.chat(message, |message| drop(on_message.send(message))).await
}

#[tauri::command]
pub async fn subscribe(daemon: State<'_, Daemon>, on_event: Channel<Option<Event>>) -> Result<(), Failure> {
    daemon.subscribe(move |event| drop(on_event.send(event))).await
}

/// The key goes from the field to the OS keychain. It's never logged, and the daemon only
/// hears that something changed.
#[tauri::command]
pub async fn save_key(daemon: State<'_, Daemon>, provider: String, key: String) -> Result<(), Failure> {
    // The keychain may ask the user something, so it must not hold up other commands.
    let name = provider.clone();
    blocking(move || secrets::save_key(&Keychain::open(), &provider, &key)).await?;
    daemon.reload_credentials(&name).await
}

/// Returns whether there was a key.
#[tauri::command]
pub async fn remove_key(daemon: State<'_, Daemon>, provider: String) -> Result<bool, Failure> {
    let name = provider.clone();
    let removed = blocking(move || Keychain::open().delete(&provider)).await?;
    daemon.reload_credentials(&name).await?;
    Ok(removed)
}

/// The sign-in under way. There's one at a time: starting another ends it.
#[derive(Default)]
pub struct SigningIn {
    moodle: Mutex<Option<moodle::SignIn>>,
    /// Dropping it stops waiting for the browser.
    waiting: Mutex<Option<oneshot::Sender<()>>>,
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens Moodle's own sign-in page in the browser. The user brings back the link it ends with.
#[tauri::command]
pub async fn begin_sign_in(app: AppHandle, signing_in: State<'_, SigningIn>) -> Result<(), Failure> {
    let settings = TomlSettings::locate(None)?.load().await?;
    let sign_in = moodle::SignIn::begin(&settings.moodle)?;
    open(&app, &sign_in.address())?;
    *held(&signing_in.moodle) = Some(sign_in);
    Ok(())
}

/// Takes that link. What's in it goes to the OS keychain and nowhere else; connecting the account
/// is a separate request to the daemon.
#[tauri::command]
pub async fn finish_sign_in(signing_in: State<'_, SigningIn>, pasted: String) -> Result<(), Failure> {
    let token = match held(&signing_in.moodle).as_ref() {
        Some(sign_in) => sign_in.token(&pasted)?,
        None => return Err(anyhow::anyhow!("open Moodle's sign-in page first").into()),
    };
    blocking(move || Keychain::open().set(Account::Moodle.as_str(), &token)).await
}

/// The other way to read Outlook: a link to the calendar, which works like a password. It goes to
/// the OS keychain and nowhere else.
#[tauri::command]
pub async fn save_calendar_link(link: String) -> Result<(), Failure> {
    let settings = TomlSettings::locate(None)?.load().await?;
    blocking(move || outlook::save_link(&settings.outlook, &Keychain::open(), &link)).await
}

/// Whether the user gave this account's client before. `google-plan` is the one that writes the
/// plan.
#[tauri::command]
pub async fn has_client(account: String) -> Result<bool, Failure> {
    let purpose = Purpose::parse(&account)?;
    blocking(move || Ok(OAuthClient::saved(&Keychain::open(), purpose).is_some())).await
}

#[derive(serde::Deserialize)]
pub struct GivenClient {
    id: String,
    /// Google's have one, Microsoft's don't.
    secret: Option<String>,
}

/// Signs in to an account that does it all in the browser, and waits until the user has. Without
/// `client`, uses the one they gave before.
#[tauri::command]
pub async fn sign_in(
    app: AppHandle,
    signing_in: State<'_, SigningIn>,
    account: String,
    client: Option<GivenClient>,
) -> Result<(), Failure> {
    let purpose = Purpose::parse(&account)?;
    let settings = TomlSettings::locate(None)?.load().await?;
    let client = match client {
        Some(given) => OAuthClient::new(&given.id, given.secret.as_deref())?,
        None => {
            blocking(move || OAuthClient::saved(&Keychain::open(), purpose).context("give the client's ID first"))
                .await?
        }
    };
    let (stop, stopped) = oneshot::channel();
    *held(&signing_in.waiting) = Some(stop);
    let waiting = accounts::begin_sign_in(purpose, &settings, client.clone()).await?;
    open(&app, waiting.address())?;
    let saved = tokio::select! {
        saved = waiting.finish() => saved?,
        _ = stopped => return Err(anyhow::anyhow!("the sign-in was cancelled").into()),
    };
    blocking(move || {
        client.save(&Keychain::open(), purpose)?;
        saved.save(&Keychain::open(), purpose)
    })
    .await
}

#[tauri::command]
pub fn cancel_sign_in(signing_in: State<'_, SigningIn>) {
    held(&signing_in.waiting).take();
}

fn open(app: &AppHandle, address: &str) -> anyhow::Result<()> {
    Ok(app.opener().open_url(address, None::<&str>)?)
}

/// The passphrase for backups, typed twice. It goes to the OS keychain and nowhere else.
#[tauri::command]
pub async fn save_passphrase(daemon: State<'_, Daemon>, passphrase: String, again: String) -> Result<(), Failure> {
    let passphrase = Passphrase::chosen(&passphrase, &again)?;
    blocking(move || Keychain::open().set(PASSPHRASE, passphrase.reveal())).await?;
    daemon.reload_credentials(PASSPHRASE).await
}

/// What the owner runs once in their Supabase project. It has what tells whether this password is right,
/// and not the password itself.
#[tauri::command]
pub async fn cloud_script(password: String, again: String) -> Result<String, Failure> {
    blocking(move || friday_infrastructure::cloud::script_for(&password, &again)).await
}

/// The passphrase of a cloud copy that this computer is about to take over, and may not have. Without one,
/// it's forgotten: the user changed their mind.
#[tauri::command]
pub async fn cloud_passphrase(daemon: State<'_, Daemon>, passphrase: Option<String>) -> Result<(), Failure> {
    let passphrase = passphrase.map(|text| Passphrase::typed(&text)).transpose()?;
    blocking(move || match passphrase {
        Some(passphrase) => Keychain::open().set(PASSPHRASE_TO_TAKE_OVER, passphrase.reveal()),
        None => Keychain::open().delete(PASSPHRASE_TO_TAKE_OVER).map(drop),
    })
    .await?;
    daemon.reload_credentials(PASSPHRASE_TO_TAKE_OVER).await
}

/// The backup that the user is looking at. It stays on this side, and only its summary is shown.
#[derive(Default)]
pub struct Restoring(Mutex<Option<Opened>>);

/// What's in a backup, for the user to recognize it.
#[derive(serde::Serialize)]
pub struct BackupSummary {
    made_at: String,
    conversations: u32,
    tasks: u32,
    events: u32,
    has_settings: bool,
}

/// Opens and checks a backup: a file, or the name of one in the folder. Changes nothing.
#[tauri::command]
pub async fn open_backup(
    restoring: State<'_, Restoring>,
    file: String,
    passphrase: String,
) -> Result<BackupSummary, Failure> {
    let settings = TomlSettings::locate(None)?.load().await?;
    let passphrase = Passphrase::typed(&passphrase)?;
    let opened = blocking(move || restore::open(&restore::find(file.trim(), &settings.backup)?, &passphrase)).await?;
    let summary = BackupSummary {
        made_at: opened.made_at().into(),
        conversations: opened.counts.conversations,
        tasks: opened.counts.tasks,
        events: opened.counts.events,
        has_settings: opened.has_settings,
    };
    *held(&restoring.0) = Some(opened);
    Ok(summary)
}

/// Puts the opened backup in place, once the user said yes. Returns the folder with what was there
/// before.
#[tauri::command]
pub async fn restore_backup(daemon: State<'_, Daemon>, restoring: State<'_, Restoring>) -> Result<String, Failure> {
    let opened = held(&restoring.0).take().context("open the backup first")?;
    let files = Files::locate(None)?;
    let aside = {
        let files = files.clone();
        blocking(move || opened.stage(&files, SystemClock.now())).await?
    };
    daemon.apply_restore(&files).await?;
    Ok(aside.display().to_string())
}

#[tauri::command]
pub fn close_backup(restoring: State<'_, Restoring>) {
    held(&restoring.0).take();
}

#[tauri::command]
pub async fn start_daemon() -> Result<(), Failure> {
    blocking(|| launch::start(&Launch::default())).await
}

/// Opens a link from a conversation in the browser. Only web links: a model could be tricked
/// into writing one that opens a file or another program.
#[tauri::command]
pub async fn open_link(app: AppHandle, url: String) -> Result<(), Failure> {
    let web = url.starts_with("https://") || url.starts_with("http://");
    if !web {
        return Err(anyhow::anyhow!("only web links can be opened").into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|err| anyhow::Error::from(err).into())
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, Failure> {
    let result = tokio::task::spawn_blocking(work).await.map_err(anyhow::Error::from)?;
    Ok(result?)
}
