//! Starting `fridayd` from a client. If it's installed as a service, the service manager
//! starts it, so it keeps restarting it and logging as usual. Otherwise it's started directly.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use directories::BaseDirs;

use crate::paths;

const LABEL: &str = "dev.friday.fridayd";
/// Long enough for a cold start. The model provider loads later, so it doesn't count.
const PATIENCE: Duration = Duration::from_secs(10);

/// Which daemon to start.
#[derive(Debug, Default)]
pub struct Launch {
    pub config: Option<PathBuf>,
    pub socket: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
enum Plan {
    Launchd(PathBuf),
    Systemd,
    Program(PathBuf),
}

/// What's on this machine.
#[derive(Default)]
struct Found {
    launchd_plist: Option<PathBuf>,
    systemd_unit: bool,
    program: Option<PathBuf>,
}

/// A daemon that isn't the usual one (a test instance, another config) is never the
/// service's business: starting the service would open the user's real data instead.
fn plan(usual: bool, found: Found) -> Result<Plan> {
    if usual {
        if let Some(plist) = found.launchd_plist {
            return Ok(Plan::Launchd(plist));
        }
        if found.systemd_unit {
            return Ok(Plan::Systemd);
        }
    }
    match found.program {
        Some(program) => Ok(Plan::Program(program)),
        None => bail!("could not find `fridayd`; install it with scripts/install.sh"),
    }
}

/// Opens a web page in the user's browser, if there is one.
pub fn browser(address: &str) {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let opened = Command::new(program)
        .arg(address)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(err) = opened {
        tracing::debug!("no browser: {err}");
    }
}

fn in_home(path: &str) -> Option<PathBuf> {
    let file = BaseDirs::new()?.home_dir().join(path);
    file.exists().then_some(file)
}

/// Where `fridayd` is: this very program, beside it, or installed.
pub fn fridayd() -> Option<PathBuf> {
    let beside_us = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("fridayd")));
    let on_path = std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join("fridayd"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    beside_us
        .into_iter()
        .chain(in_home(".cargo/bin/fridayd"))
        .chain(on_path)
        .find(|file| file.is_file())
}

fn look() -> Found {
    Found {
        launchd_plist: in_home(&format!("Library/LaunchAgents/{LABEL}.plist")).filter(|_| cfg!(target_os = "macos")),
        systemd_unit: cfg!(target_os = "linux") && in_home(".config/systemd/user/fridayd.service").is_some(),
        program: fridayd(),
    }
}

/// Starts `fridayd` and waits until it answers. Blocks, so call it from a thread that may.
pub fn start(launch: &Launch) -> Result<()> {
    let socket = match &launch.socket {
        Some(socket) => socket.clone(),
        None => paths::socket_path()?,
    };
    if answers(&socket) {
        return Ok(());
    }
    let usual = launch.config.is_none()
        && launch.socket.is_none()
        && std::env::var_os("FRIDAY_DATA_DIR").is_none()
        && std::env::var_os("FRIDAY_CONFIG").is_none();
    match plan(usual, look())? {
        Plan::Launchd(plist) => launchd(&plist)?,
        Plan::Systemd => run(Command::new("systemctl").args(["--user", "start", "fridayd"]))?,
        Plan::Program(program) => spawn(&program, launch)?,
    }
    let deadline = Instant::now() + PATIENCE;
    while !answers(&socket) {
        if Instant::now() > deadline {
            bail!("fridayd was started but doesn't answer; see its log (docs/operations.md)");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(unix)]
fn answers(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

#[cfg(not(unix))]
fn answers(_socket: &Path) -> bool {
    false
}

#[cfg(unix)]
fn launchd(plist: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    // launchd names a login session by user id, and the user owns this file.
    let session = format!("gui/{}", std::fs::metadata(plist)?.uid());
    // Fails when the service is loaded but stopped, which the next command handles.
    let _ = run(Command::new("launchctl").arg("bootstrap").arg(&session).arg(plist));
    run(Command::new("launchctl").args(["kickstart", &format!("{session}/{LABEL}")]))
}

#[cfg(not(unix))]
fn launchd(_plist: &Path) -> Result<()> {
    bail!("launchd is only on macOS")
}

fn run(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.output().with_context(|| format!("could not run {program}"))?;
    if !output.status.success() {
        bail!("{program} failed: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(())
}

/// Starts the program on its own, so that it outlives us and Ctrl-C here doesn't reach it.
fn spawn(program: &Path, launch: &Launch) -> Result<()> {
    let dir = paths::data_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let log = std::fs::File::create(dir.join("fridayd.log")).context("could not create the log")?;
    let mut command = Command::new(program);
    if let Some(config) = &launch.config {
        command.arg("--config").arg(config);
    }
    if let Some(socket) = &launch.socket {
        command.arg("--socket").arg(socket);
    }
    command.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
        .spawn()
        .with_context(|| format!("could not start {}", program.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn everything() -> Found {
        Found {
            launchd_plist: Some("agent.plist".into()),
            systemd_unit: true,
            program: Some("fridayd".into()),
        }
    }

    #[test]
    fn an_installed_service_is_started_by_its_manager() {
        assert_eq!(plan(true, everything()).unwrap(), Plan::Launchd("agent.plist".into()));
        let linux = Found {
            launchd_plist: None,
            ..everything()
        };
        assert_eq!(plan(true, linux).unwrap(), Plan::Systemd);
    }

    #[test]
    fn a_test_instance_never_touches_the_service() {
        assert_eq!(plan(false, everything()).unwrap(), Plan::Program("fridayd".into()));
        assert!(plan(false, Found::default()).is_err());
    }
}
