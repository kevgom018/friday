//! Friday's domain model: what conversations, goals, tasks, events, approvals and settings
//! *are*, and the rules they never break. One module per bounded context.
//!
//! Nothing here does I/O. Storage is described by repository traits that
//! `friday-infrastructure` implements, and the current time is always passed in. See
//! docs/architecture.md and docs/decisions/0016-domain-driven-design.md.
//!
//! Each aggregate wraps a `*State` struct. Anyone can read the state (`task.title`), but
//! only the aggregate's own methods change it, so its rules always hold.

pub mod approvals;
pub mod assistant;
pub mod audit;
pub mod backups;
pub mod cloud;
pub mod conversations;
pub mod devices;
pub mod events;
pub mod integrations;
pub mod mail;
pub mod messages;
pub mod models;
pub mod notifications;
pub mod planning;
pub mod schedule;
pub mod settings;
mod shared;
pub mod web;
pub mod work;

pub use shared::{Change, ClientSource, Timestamp, Title};
