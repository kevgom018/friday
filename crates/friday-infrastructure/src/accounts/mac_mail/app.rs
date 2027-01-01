//! Running the script that asks Mail, and saying what's wrong when it can't.

use std::fmt;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde::de::DeserializeOwned;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep, timeout};

const SCRIPT: &str = include_str!("mail.applescript");
/// How long Mail may take to open.
const OPENING: Duration = Duration::from_secs(20);
/// How much longer than its own limit the script gets to say that it's over.
const TO_SAY_SO: Duration = Duration::from_secs(3);

pub struct App {
    /// A program in the place of `osascript`, in tests.
    test_program: Option<String>,
    /// Mail answers one thing at a time. Asking more at once only makes all of it late.
    asking: Mutex<()>,
}

/// Why Mail didn't answer. Never in macOS's own words: they can have the names of accounts in them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    Closed,
    Refused,
    Slow(u64),
    NoAccount,
    NoEmail,
    Unknown(i32),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => {
                f.write_str("Mail is closed, and Friday couldn't open it; open it on the Mac and try again")
            }
            Self::Refused => f.write_str(
                "macOS doesn't let Friday use the Mail app. On the Mac, open System Settings → Privacy & Security → \
                 Automation, turn on Mail under `fridayd`, and try again",
            ),
            Self::Slow(seconds) => write!(
                f,
                "Mail didn't answer within {seconds} seconds. It may be busy, or macOS may be asking on the Mac \
                 whether `fridayd` can control Mail; look there and try again"
            ),
            Self::NoAccount => f.write_str(
                "the account that Friday reads isn't in Mail any more, or is turned off there; add it again in Mail, \
                 or choose one with `friday integrations connect mail` or in Settings → Connections",
            ),
            Self::NoEmail => f.write_str("that email isn't in Mail any more; search again"),
            Self::Unknown(code) => write!(f, "Mail answered with a problem that Friday doesn't know ({code})"),
        }
    }
}

impl std::error::Error for Trouble {}

impl Trouble {
    /// The numbers are macOS's, except those that the script makes up.
    fn of(code: i32, limit: Duration) -> Self {
        match code {
            // Not running, or it quit in the middle.
            -600 | -609 => Self::Closed,
            -1743 | -1744 => Self::Refused,
            -1712 => Self::Slow(limit.as_secs()),
            1001 => Self::NoAccount,
            1002 => Self::NoEmail,
            code => Self::Unknown(code),
        }
    }
}

/// `... execution error: Mail got an error: AppleEvent timed out. (-1712)`: the number, and nothing else.
fn code(said: &str) -> Option<i32> {
    let (_, last) = said.trim_end().rsplit_once('(')?;
    last.strip_suffix(')')?.parse().ok()
}

impl App {
    pub fn new(test_program: Option<String>) -> Self {
        Self {
            test_program,
            asking: Mutex::default(),
        }
    }

    /// Asks, and opens Mail first if it's closed: in the background, and hidden. Also says whether it did.
    pub async fn ask_open<T: DeserializeOwned>(
        &self,
        step: &str,
        args: &[String],
        until: Instant,
    ) -> Result<(T, bool)> {
        let _asking = self.asking.lock().await;
        match self.ask(step, args, until).await {
            Err(err) if is(&err, Trouble::Closed) => {}
            answer => return Ok((answer?, false)),
        }
        self.open().await?;
        let opened_by = (Instant::now() + OPENING).min(until);
        loop {
            match self.ask(step, args, until).await {
                // Its accounts can take a moment to be there.
                Err(err)
                    if (is(&err, Trouble::Closed) || is(&err, Trouble::NoAccount)) && Instant::now() < opened_by =>
                {
                    sleep(Duration::from_millis(500)).await;
                }
                answer => return Ok((answer?, true)),
            }
        }
    }

    async fn ask<T: DeserializeOwned>(&self, step: &str, args: &[String], until: Instant) -> Result<T> {
        // The script knows only whole seconds.
        let limit = Duration::from_secs(until.saturating_duration_since(Instant::now()).as_secs().max(1));
        let mut command = Command::new(self.test_program.as_deref().unwrap_or("/usr/bin/osascript"));
        command
            .args(["-", step, &limit.as_secs().to_string()])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let running = async {
            let mut process = command.spawn()?;
            if let Some(mut input) = process.stdin.take() {
                // If it stopped already, its answer says why.
                let _ = input.write_all(SCRIPT.as_bytes()).await;
            }
            process.wait_with_output().await
        };
        let Ok(output) = timeout(limit + TO_SAY_SO, running).await else {
            return Err(Trouble::Slow(limit.as_secs()).into());
        };
        let output = output.map_err(|_| anyhow!("Friday couldn't run `osascript`, which is how she asks Mail"))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(Trouble::of(code(&said).unwrap_or_default(), limit).into());
        }
        // Serde's message could quote an email.
        serde_json::from_slice(&output.stdout).map_err(|_| anyhow!("Mail's answer made no sense"))
    }

    async fn open(&self) -> Result<()> {
        let mut command = match &self.test_program {
            Some(program) => {
                let mut command = Command::new(program);
                command.arg("open");
                command
            }
            None => {
                let mut command = Command::new("/usr/bin/open");
                // Not in front (-g), and hidden (-j).
                command.args(["-g", "-j", "-b", "com.apple.mail"]);
                command
            }
        };
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        match command.status().await {
            Ok(status) if status.success() => Ok(()),
            _ => Err(Trouble::Closed.into()),
        }
    }
}

pub fn is(err: &anyhow::Error, trouble: Trouble) -> bool {
    err.downcast_ref::<Trouble>() == Some(&trouble)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_number_of_an_error_is_used() {
        let said = "-:99:119: execution error: Mail got an error: Can’t get account \"Ana (UPR)\". (-1728)\n";
        assert_eq!(code(said), Some(-1728));
        assert_eq!(code("no number"), None);
        let limit = Duration::from_secs(9);
        for (code, trouble) in [
            (-600, Trouble::Closed),
            (-1743, Trouble::Refused),
            (-1712, Trouble::Slow(9)),
            (1001, Trouble::NoAccount),
            (1002, Trouble::NoEmail),
            (-1728, Trouble::Unknown(-1728)),
        ] {
            assert_eq!(Trouble::of(code, limit), trouble);
        }
        assert!(!Trouble::of(-1728, limit).to_string().contains("Ana"));
        assert!(Trouble::Refused.to_string().contains("Automation"));
    }

    /// Nothing in the script may change what's in Mail: this looks at each command and each `set`.
    #[test]
    fn the_script_only_reads() {
        let code: Vec<&str> = SCRIPT
            .lines()
            .map(|line| line.split("--").next().unwrap_or_default().trim())
            .filter(|line| !line.is_empty())
            .collect();
        for command in [
            "delete",
            "move",
            "duplicate",
            "make",
            "send",
            "save",
            "open",
            "close",
            "activate",
            "launch",
            "reply",
            "forward",
            "redirect",
            "bounce",
            "synchronize",
            "extract",
            "perform",
            "import",
            "do",
            "run",
            "quit",
            "check",
            "mailto",
            "GetURL",
        ] {
            let used = code.iter().find(|line| {
                let is_first = line.starts_with(&format!("{command} "));
                is_first || line.contains(&format!("to {command} ")) || line.contains(&format!("then {command} "))
            });
            assert_eq!(used, None, "`{command}`");
        }
        assert!(!SCRIPT.contains("do shell script") && !SCRIPT.contains("System Events"));
        // `set X to`, where X is a variable of the script: never `set read status of one to`.
        for line in code {
            for set in line.split("set ").skip(1).filter(|set| set.contains(" to ")) {
                let target = set.split(" to ").next().unwrap_or_default();
                let is_variable = target.chars().all(|c| c.is_ascii_alphanumeric());
                let is_known = [
                    "end of found",
                    "end of theTimes",
                    "end of theNames",
                    "AppleScript's text item delimiters",
                ];
                assert!(is_variable || is_known.contains(&target), "{line}");
            }
        }
    }

    /// Only whether it's AppleScript that fits Mail's own words. It isn't run.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_script_compiles() {
        let dir = tempfile::tempdir().unwrap();
        let (source, compiled) = (dir.path().join("mail.applescript"), dir.path().join("mail.scpt"));
        std::fs::write(&source, SCRIPT).unwrap();
        let output = std::process::Command::new("/usr/bin/osacompile")
            .arg("-o")
            .args([&compiled, &source])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
}
