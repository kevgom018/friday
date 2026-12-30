/// Listing the commands makes each one need a permission in capabilities/main.json.
const COMMANDS: &[&str] = &[
    "request",
    "chat",
    "subscribe",
    "save_key",
    "remove_key",
    "start_daemon",
    "open_link",
];

fn main() {
    let app = tauri_build::AppManifest::new().commands(COMMANDS);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(app))
        .expect("could not prepare the Tauri build");
}
