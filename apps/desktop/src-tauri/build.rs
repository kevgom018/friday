/// Listing the commands makes each one need a permission in capabilities/main.json.
const COMMANDS: &[&str] = &[
    "request",
    "chat",
    "subscribe",
    "save_key",
    "remove_key",
    "begin_sign_in",
    "finish_sign_in",
    "save_calendar_link",
    "has_client",
    "sign_in",
    "cancel_sign_in",
    "save_passphrase",
    "cloud_script",
    "cloud_passphrase",
    "open_backup",
    "restore_backup",
    "close_backup",
    "start_daemon",
    "open_link",
];

fn main() {
    let app = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app))
        .expect("could not prepare the Tauri build");
}
