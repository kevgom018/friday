//! Where this is: which computer, and which file on it. Copying the data folder to another computer, or
//! beside itself, gives another place, so the two can't pass for each other.

use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};

/// What the system calls this computer. It stays the same when it's installed again.
fn computer() -> &'static str {
    static FOUND: OnceLock<String> = OnceLock::new();
    FOUND.get_or_init(|| look_up().unwrap_or_default())
}

#[cfg(target_os = "macos")]
fn look_up() -> Option<String> {
    let mut command = std::process::Command::new("/usr/sbin/ioreg");
    let output = command.args(["-rd1", "-c", "IOPlatformExpertDevice"]).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let line = text.lines().find(|line| line.contains("IOPlatformUUID"))?;
    Some(line.rsplit('"').nth(1)?.to_string())
}

#[cfg(not(target_os = "macos"))]
fn look_up() -> Option<String> {
    let text = std::fs::read_to_string("/etc/machine-id").ok()?;
    Some(text.trim().to_string())
}

/// The number that the file has on its disk. A copy gets another one, and moving it keeps it.
#[cfg(unix)]
fn file_number(path: &Path) -> Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path)?.ino())
}

#[cfg(not(unix))]
fn file_number(_: &Path) -> Result<u64> {
    Ok(0)
}

/// Only a hash of it is kept, and it's never sent. Runs another program the first time.
pub fn of(database: Option<&Path>) -> Result<String> {
    let file = match database {
        Some(path) if !path.as_os_str().is_empty() => {
            file_number(path).with_context(|| format!("could not look at {}", path.display()))?
        }
        // One in memory, in tests.
        _ => 0,
    };
    let text = format!("friday-place\0{}\0{file}", computer());
    let hash = Sha256::digest(text.as_bytes());
    Ok(hash.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_file_is_in_another_place() {
        let dir = tempfile::tempdir().unwrap();
        let (file, moved) = (dir.path().join("friday.db"), dir.path().join("moved.db"));
        std::fs::write(&file, "x").unwrap();
        let place = of(Some(&file)).unwrap();
        assert_eq!(place, of(Some(&file)).unwrap());
        std::fs::rename(&file, &moved).unwrap();
        assert_eq!(place, of(Some(&moved)).unwrap(), "only moved");
        std::fs::copy(&moved, &file).unwrap();
        assert_ne!(place, of(Some(&file)).unwrap());
        assert!(!computer().is_empty(), "the computer has no name of its own");
        assert!(!place.contains(computer()));
    }
}
