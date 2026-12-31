//! One device's WebSocket. On this computer, a client opens a connection for each thing it does. A
//! phone has one for all of them, divided into **lanes**: each lane is a [`Connection`] of its own, and
//! every message says which lane it's for (docs/ipc-protocol.md).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use friday_application::devices::Visitor;
use friday_core::{Caller, Connection, Friday};
use friday_protocol::{ClientMessage, DaemonMessage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::time::{Instant, interval_at, timeout};
use tokio_util::sync::CancellationToken;

/// Longer than any question. What a device sends is only ever typed.
pub const LONGEST_MESSAGE: usize = 256 * 1024;
const MOST_LANES: usize = 32;
/// Messages that wait for a slow phone. After that, whatever produces them waits too.
const QUEUE: usize = 256;
/// Requests that wait their turn in a lane.
const LANE_QUEUE: usize = 16;
/// A message that takes longer to leave means that nobody is there.
const PATIENCE: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(20);
const GOODBYE: Duration = Duration::from_secs(1);
/// Without a word for this long, not even an answer to a ping.
const SILENCE: Duration = Duration::from_secs(60);

/// Why a socket was closed. The numbers from 4000 on are for applications.
const REVOKED: u16 = 4001;
const TURNED_OFF: u16 = 4002;
const TOO_MUCH: u16 = 4003;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Incoming {
    lane: u32,
    /// Missing to close the lane. What was asked for there is still done.
    message: Option<Value>,
}

#[derive(Serialize)]
struct Outgoing<'a> {
    lane: u32,
    message: &'a DaemonMessage,
}

type Request = Result<ClientMessage, String>;

/// Talks to a device until either of them leaves.
pub async fn converse(friday: Arc<Friday>, visitor: Visitor, mut socket: WebSocket, closed: CancellationToken) {
    let because = tokio::select! {
        // In this order: once it's revoked, nothing else counts.
        biased;
        () = visitor.ended.cancelled() => Some((REVOKED, "revoked")),
        () = closed.cancelled() => Some((TURNED_OFF, "turned off")),
        because = carry(&friday, &visitor, &mut socket) => because,
    };
    if let Some((code, reason)) = because {
        let reason = reason.into();
        let goodbye = socket.send(Message::Close(Some(CloseFrame { code, reason })));
        // Whether it hears that doesn't matter.
        let _ = timeout(GOODBYE, goodbye).await;
    }
}

/// Carries messages both ways. Returns when the device is gone, or why it has to go.
async fn carry(friday: &Arc<Friday>, visitor: &Visitor, socket: &mut WebSocket) -> Option<(u16, &'static str)> {
    let (out, mut queue) = mpsc::channel(QUEUE);
    let mut lanes = Lanes {
        friday,
        visitor,
        out,
        open: HashMap::new(),
    };
    let mut pings = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    let mut heard = Instant::now();
    loop {
        // `lanes` has a sender, so the queue never ends.
        let message = tokio::select! {
            received = socket.recv() => {
                let Some(Ok(message)) = received else { return None };
                heard = Instant::now();
                if let Err(because) = lanes.take(message) {
                    return because;
                }
                continue;
            }
            Some(message) = queue.recv() => message,
            _ = pings.tick() => {
                if heard.elapsed() > SILENCE {
                    return None;
                }
                if let Err(err) = friday.devices().seen(visitor.device.id).await {
                    tracing::warn!("couldn't note that a device is in use: {err:#}");
                }
                Message::Ping(Default::default())
            }
        };
        if !matches!(timeout(PATIENCE, socket.send(message)).await, Ok(Ok(()))) {
            return None;
        }
    }
}

struct Lanes<'a> {
    friday: &'a Arc<Friday>,
    visitor: &'a Visitor,
    out: mpsc::Sender<Message>,
    open: HashMap<u32, mpsc::Sender<Request>>,
}

impl Lanes<'_> {
    /// Hands a message to its lane, without waiting. Fails if the connection has to end, with why.
    fn take(&mut self, message: Message) -> Result<(), Option<(u16, &'static str)>> {
        let text = match message {
            Message::Text(text) => text,
            Message::Close(_) => return Err(None),
            Message::Ping(_) | Message::Pong(_) => return Ok(()),
            Message::Binary(_) => return Err(Some((TOO_MUCH, "not understood"))),
        };
        let Ok(Incoming { lane, message }) = serde_json::from_str(&text) else {
            return Err(Some((TOO_MUCH, "not understood")));
        };
        let Some(message) = message else {
            self.open.remove(&lane);
            return Ok(());
        };
        if !self.open.contains_key(&lane) && self.open.len() == MOST_LANES {
            return Err(Some((TOO_MUCH, "too many lanes")));
        }
        let requests = self.open.entry(lane).or_insert_with(|| {
            let (sender, requests) = mpsc::channel(LANE_QUEUE);
            let caller = Caller::device(&self.visitor.device, self.visitor.ended.clone());
            // Not stopped with the socket: what the user asked for is done, even if they've lost their
            // connection in the meantime.
            tokio::spawn(serve_lane(
                self.friday.clone(),
                caller,
                lane,
                requests,
                self.out.clone(),
            ));
            sender
        });
        let request = serde_json::from_value(message).map_err(|err| err.to_string());
        match requests.try_send(request) {
            Ok(()) => Ok(()),
            Err(_) => Err(Some((TOO_MUCH, "too many requests at once"))),
        }
    }
}

async fn serve_lane(
    friday: Arc<Friday>,
    caller: Caller,
    lane: u32,
    mut requests: mpsc::Receiver<Request>,
    out: mpsc::Sender<Message>,
) {
    let (mut connection, mut outgoing) = Connection::open(friday, caller);
    let work = async {
        while let Some(request) = requests.recv().await {
            match request {
                Ok(message) => connection.handle(message).await,
                Err(why) => connection.malformed(&why),
            }
        }
    };
    let report = async {
        while let Some(message) = outgoing.recv().await {
            let Ok(text) = serde_json::to_string(&Outgoing {
                lane,
                message: &message,
            }) else {
                continue;
            };
            // If nobody is there any more, this goes on, so that `work` isn't cut off.
            let _ = out.send(Message::Text(text.into())).await;
        }
    };
    tokio::select! {
        () = work => {}
        () = report => {}
    }
}
