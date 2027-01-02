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
        .run(context())
        .context("could not start the app")
}

/// What `tauri.conf.json` and `capabilities/` say, built into the program.
#[cfg(unix)]
fn context<R: tauri::Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

#[cfg(not(unix))]
fn main() {
    eprintln!("Friday's app needs fridayd, which runs on macOS and Linux only for now.");
    std::process::exit(1);
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::BTreeSet;
    use tauri::{test, webview::InvokeRequest};

    /// The names between two marks in a file, each with `before` in front of it and `after` behind it.
    fn names<'a>(text: &'a str, before: &str, after: &str) -> BTreeSet<&'a str> {
        let parts = text.split(before).skip(1);
        let names = parts.filter_map(|part| part.split_once(after)).map(|(name, _)| name);
        names
            .filter(|name| name.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
            .collect()
    }

    /// A command that's missing in `build.rs` or `capabilities/main.json` still builds, and is refused when
    /// somebody presses the button. So this asks Tauri for each one, with the app's own permissions.
    #[test]
    fn the_window_may_call_every_command() {
        let (_, handled) = include_str!("main.rs").split_once("generate_handler![").unwrap();
        let handled = names(handled.split_once(']').unwrap().0, "commands::", ",");
        let called = include_str!("../../src/tauri.ts").replace("<DaemonMessage>", "");
        let called = names(&called, "call(\"", "\"");
        assert!(called.len() > 10, "only found {called:?}");
        assert_eq!(
            called, handled,
            "the interface calls the left ones, main.rs has the right ones"
        );

        let app = test::mock_builder().build(super::context()).unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default());
        let window = window.build().unwrap();
        let is_allowed = |command: &str| {
            let request = InvokeRequest {
                cmd: command.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: Default::default(),
                headers: Default::default(),
                invoke_key: test::INVOKE_KEY.to_string(),
            };
            let answer = test::get_ipc_response(&window, request).unwrap_err().to_string();
            // This pretend app has no commands, so Tauri only says this about one that it let through.
            answer.contains(&format!("Command {command} not found"))
        };
        assert!(!is_allowed("anything_else"), "Tauri lets everything through here");
        let refused: Vec<_> = called.iter().filter(|name| !is_allowed(name)).collect();
        assert!(
            refused.is_empty(),
            "add them to build.rs and capabilities/main.json: {refused:?}"
        );
    }
}
