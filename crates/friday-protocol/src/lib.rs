//! The protocol between `fridayd` and its clients: one JSON object per line over a local
//! socket. docs/ipc-protocol.md is the reference; keep it in step with this crate.
//!
//! These types are the wire format, separate from the domain model on purpose: the model
//! can change without breaking clients, and clients never depend on Friday's insides.

pub mod capabilities;
#[cfg(unix)]
mod client;
mod framing;
#[cfg(test)]
mod generated;
mod messages;
mod records;

#[cfg(unix)]
pub use client::{Client, ConnectError};
pub use framing::{Malformed, recv, send};
pub use messages::{ClientMessage, DaemonMessage, Event, PROTOCOL_VERSION};
pub use records::*;
