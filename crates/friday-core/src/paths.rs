//! Where Friday keeps its files on each OS.
//!
//! macOS: `~/Library/Application Support/friday`
//! Linux: `~/.config/friday` (config) and `~/.local/share/friday` (data)
//! Windows: `%APPDATA%\friday`

use std::path::PathBuf;

use anyhow::{Context, Result};
use directories::ProjectDirs;

fn dirs() -> Result<ProjectDirs> {
    ProjectDirs::from("", "", "friday").context("could not find your home directory")
}

pub fn config_file() -> Result<PathBuf> {
    Ok(dirs()?.config_dir().join("friday.toml"))
}

pub fn data_dir() -> Result<PathBuf> {
    Ok(dirs()?.data_dir().to_path_buf())
}

/// The socket `fridayd` listens on and the CLI connects to.
pub fn socket_path() -> Result<PathBuf> {
    let dirs = dirs()?;
    // On Linux prefer $XDG_RUNTIME_DIR, which is private to the user and cleared at logout.
    let dir = dirs.runtime_dir().unwrap_or_else(|| dirs.data_dir());
    Ok(dir.join("fridayd.sock"))
}
