//! Friday's desktop app. This side only connects the interface (TypeScript, in `../src`) to
//! `fridayd`, the OS keychain and the operating system; it has no features of its own.

// No console window next to the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(unix)]
mod commands;
#[cfg(unix)]
mod daemon;

#[cfg(unix)]
fn main() -> anyhow::Result<()> {
    use anyhow::Context;
    use tauri::Manager;
    use tracing_subscriber::EnvFilter;

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")))
        .with_writer(std::io::stderr)
        .init();
    let daemon = daemon::Daemon::new(friday_infrastructure::paths::socket_path()?);
    let mut app = tauri::Builder::default();
    // A test instance has its own data, so it may run beside the usual app.
    if std::env::var_os("FRIDAY_DATA_DIR").is_none() {
        app = app
            .plugin(tauri_plugin_single_instance::init(|app, _, _| {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }))
            .plugin(tauri_plugin_window_state::Builder::default().build());
    }
    app.plugin(tauri_plugin_opener::init())
        .manage(daemon)
        .manage(commands::SigningIn::default())
        .manage(commands::Restoring::default())
        .invoke_handler(tauri::generate_handler![
            commands::request,
            commands::chat,
            commands::subscribe,
            commands::save_key,
            commands::remove_key,
            commands::begin_sign_in,
            commands::finish_sign_in,
            commands::save_calendar_link,
            commands::has_client,
            commands::sign_in,
            commands::cancel_sign_in,
            commands::save_passphrase,
            commands::cloud_script,
            commands::cloud_passphrase,
            commands::open_backup,
            commands::restore_backup,
            commands::close_backup,
            commands::start_daemon,
            commands::open_link,
        ])
        .run(tauri::generate_context!())
        .context("could not start the app")
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Friday's app needs fridayd, which runs on macOS and Linux only for now.");
    std::process::exit(1);
}
