//! What the interface can call (`../src/tauri.ts`). A Tauri *command* is a Rust function that
//! TypeScript calls by name; a `Channel` sends it more than one answer.

use friday_infrastructure::launch::{self, Launch};
use friday_infrastructure::secrets;
use friday_protocol::{ClientMessage, DaemonMessage, Event};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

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
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err(anyhow::anyhow!("no key entered").into());
    }
    // The keychain may ask the user something, so it must not hold up other commands.
    blocking(move || secrets::set(&provider, &key)).await?;
    daemon.reload_credentials().await
}

/// Returns whether there was a key.
#[tauri::command]
pub async fn remove_key(daemon: State<'_, Daemon>, provider: String) -> Result<bool, Failure> {
    let removed = blocking(move || secrets::delete(&provider)).await?;
    daemon.reload_credentials().await?;
    Ok(removed)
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
