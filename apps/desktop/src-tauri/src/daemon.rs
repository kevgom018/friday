//! Talks to `fridayd` for the interface. Knows nothing about Tauri, so it can be tested
//! against a real daemon.

use std::path::PathBuf;
use std::time::Duration;

use friday_infrastructure::backups::{Files, restore};
use friday_protocol::{Client, ClientMessage, ConnectError, DaemonMessage, Event};
use serde::Serialize;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

/// How long putting a backup in place may take.
const RESTORE_PATIENCE: Duration = Duration::from_secs(30);

/// Why something didn't work, in the shape the interface expects (`src/transport.ts`).
#[derive(Debug, PartialEq, Serialize)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    NotRunning,
    WrongVersion,
    /// The daemon answered with an error, or something else went wrong.
    Failed,
}

impl From<ConnectError> for Failure {
    fn from(err: ConnectError) -> Self {
        let kind = match err {
            ConnectError::NotRunning => FailureKind::NotRunning,
            ConnectError::WrongVersion { .. } => FailureKind::WrongVersion,
            ConnectError::Broken(_) => FailureKind::Failed,
        };
        Self {
            kind,
            message: err.to_string(),
        }
    }
}

impl From<anyhow::Error> for Failure {
    fn from(err: anyhow::Error) -> Self {
        Self {
            kind: FailureKind::Failed,
            message: format!("{err:#}"),
        }
    }
}

pub struct Daemon {
    socket: PathBuf,
    /// The interface has one subscription. Reloading the page starts another, which ends it.
    subscription: Mutex<Option<JoinHandle<()>>>,
}

impl Daemon {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            socket,
            subscription: Mutex::new(None),
        }
    }

    /// Each request has a connection of its own, so a slow one never holds up another.
    pub async fn request(&self, message: ClientMessage) -> Result<DaemonMessage, Failure> {
        let mut client = Client::connect(&self.socket).await?;
        Ok(client.request(&message).await?)
    }

    /// Runs a turn, handing over every message about it. Returns when it's over.
    pub async fn chat(&self, message: ClientMessage, on_message: impl Fn(DaemonMessage)) -> Result<(), Failure> {
        let mut client = Client::connect(&self.socket).await?;
        client.send(&message).await?;
        loop {
            let message = client.next().await?;
            let over = matches!(
                message,
                DaemonMessage::Done { .. }
                    | DaemonMessage::Cancelled
                    | DaemonMessage::AlreadyStarted { .. }
                    | DaemonMessage::Error { .. }
            );
            on_message(message);
            if over {
                return Ok(());
            }
        }
    }

    /// Returns once events are flowing. `on_event` gets `None` when the daemon goes away.
    pub async fn subscribe(&self, on_event: impl Fn(Option<Event>) + Send + 'static) -> Result<(), Failure> {
        // Held throughout, so of two calls at once the later one wins.
        let mut subscription = self.subscription.lock().await;
        let mut client = Client::connect(&self.socket).await?;
        client.request(&ClientMessage::Subscribe).await?;
        let task = tokio::spawn(async move {
            loop {
                match client.next().await {
                    Ok(DaemonMessage::Event { event }) => on_event(Some(event)),
                    Ok(other) => tracing::debug!("not an event: {other:?}"),
                    Err(_) => return on_event(None),
                }
            }
        });
        if let Some(previous) = subscription.replace(task) {
            previous.abort();
        }
        Ok(())
    }

    /// Has the daemon start again with the backup that was put ready, and waits until it has.
    pub async fn apply_restore(&self, files: &Files) -> Result<(), Failure> {
        match self.request(ClientMessage::ApplyRestore).await {
            Ok(_) => {}
            // Then nothing uses the database, so it can be done here.
            Err(failure) if failure.kind == FailureKind::NotRunning => {
                restore::finish(files)?;
                return Ok(());
            }
            Err(failure) => {
                restore::cancel(files)?;
                return Err(failure);
            }
        }
        let moved_in = async {
            while restore::is_ready(files) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let in_time = tokio::time::timeout(RESTORE_PATIENCE, moved_in).await;
        Ok(in_time.map_err(|_| anyhow::anyhow!("fridayd didn't put the backup in place; its log says why"))?)
    }

    /// Tells the daemon which key changed. Without a daemon there's nobody to tell.
    pub async fn reload_credentials(&self, name: &str) -> Result<(), Failure> {
        let changed = ClientMessage::ReloadCredentials {
            name: Some(name.into()),
        };
        match self.request(changed).await {
            Err(failure) if failure.kind == FailureKind::NotRunning => Ok(()),
            result => result.map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use friday_testkit::{stream, text, tool};
    use serde_json::json;
    use tokio::sync::mpsc;

    use super::*;

    fn chat(words: &str) -> ClientMessage {
        ClientMessage::Chat {
            conversation: None,
            text: words.into(),
            source: "app".into(),
            key: None,
        }
    }

    #[tokio::test]
    async fn without_a_daemon_it_says_so() {
        let daemon = Daemon::new("/tmp/friday-no-such-daemon.sock".into());
        let failure = daemon.request(ClientMessage::Status).await.unwrap_err();
        assert_eq!(failure.kind, FailureKind::NotRunning);
        assert_eq!(
            serde_json::to_value(&failure).unwrap(),
            json!({"kind": "not_running", "message": "fridayd isn't running"})
        );
        daemon.reload_credentials("gemini").await.unwrap();
        assert!(daemon.subscribe(|_| ()).await.is_err());
    }

    #[tokio::test]
    async fn a_turn_is_seen_by_its_chat_and_by_the_subscription() {
        let real = friday_testkit::Daemon::start().await;
        real.script.push([stream(&["Good ", "evening."])]);
        let daemon = Daemon::new(real.socket());
        let (events, mut seen) = mpsc::unbounded_channel();
        daemon.subscribe(move |event| drop(events.send(event))).await.unwrap();
        let messages = Mutex::new(Vec::new());
        daemon
            .chat(chat("hello"), |message| messages.lock().unwrap().push(message))
            .await
            .unwrap();
        let messages = messages.into_inner().unwrap();
        assert!(matches!(messages.first(), Some(DaemonMessage::TurnStarted { .. })));
        assert!(matches!(messages.last(), Some(DaemonMessage::Done { text }) if text == "Good evening."));
        let mut deltas = String::new();
        while let Some(Some(event)) = seen.recv().await {
            match event {
                Event::TextDelta { text, .. } => deltas += &text,
                Event::TurnFinished { ok, .. } => {
                    assert!(ok);
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(deltas, "Good evening.");
        // The daemon going away is reported too.
        drop(real);
        let last = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Some(_)) = seen.recv().await {}
        });
        last.await.expect("told that the daemon is gone");
    }

    #[tokio::test]
    async fn a_backup_takes_the_place_of_the_daemons_data() {
        let real = friday_testkit::Daemon::start().await;
        let daemon = Daemon::new(real.socket());
        let files = Files {
            data: real.dir.path().into(),
            settings: real.dir.path().join("friday.toml"),
        };
        assert!(daemon.apply_restore(&files).await.is_err(), "none is ready");

        let goal = |title: &str| {
            ClientMessage::SaveGoal(friday_protocol::GoalChanges {
                title: Some(title.into()),
                ..Default::default()
            })
        };
        daemon.request(goal("Before")).await.unwrap();
        let DaemonMessage::Backups { backups } = daemon.request(ClientMessage::MakeBackup).await.unwrap() else {
            panic!("no backups");
        };
        daemon.request(goal("After")).await.unwrap();
        let file = real.dir.path().join("backups").join(&backups.items[0].name);
        let passphrase = friday_domain::backups::Passphrase::typed(friday_testkit::PASSPHRASE).unwrap();
        let opened = restore::open(&file, &passphrase).unwrap();
        opened
            .stage(&files, friday_domain::Timestamp::parse("2027-01-12T07:00:00Z").unwrap())
            .unwrap();
        daemon.apply_restore(&files).await.unwrap();
        // It listens again a moment after the files are in.
        let board = loop {
            match daemon.request(ClientMessage::ListWork { include_closed: false }).await {
                Ok(DaemonMessage::Work { goals, .. }) => break goals,
                _ => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        };
        assert_eq!(
            board.iter().map(|goal| goal.title.as_str()).collect::<Vec<_>>(),
            ["Before"]
        );
    }

    #[tokio::test]
    async fn another_connection_approves_what_a_chat_asks() {
        let real = friday_testkit::Daemon::start().await;
        real.script
            .push([tool("save_note", json!({"text": "buy milk"})), text("Noted.")]);
        let daemon = Arc::new(Daemon::new(real.socket()));
        let (asked, mut approvals) = mpsc::unbounded_channel();
        let chatting = tokio::spawn({
            let daemon = daemon.clone();
            async move {
                daemon
                    .chat(chat("note it"), move |message| {
                        if let DaemonMessage::ConfirmRequest { approval, .. } = message {
                            asked.send(approval).unwrap();
                        }
                    })
                    .await
            }
        });
        let approval = approvals.recv().await.unwrap();
        daemon
            .request(ClientMessage::AnswerApproval {
                approval,
                approve: true,
                source: "app".into(),
            })
            .await
            .unwrap();
        chatting.await.unwrap().unwrap();
        assert_eq!(real.script.left(), 0);
    }
}
