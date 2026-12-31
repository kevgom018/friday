//! The **planner**: when to do the work that has to be done, around everything else in the
//! user's days. All of it is plain arithmetic: the model never picks a time
//! (docs/decisions/0010-planner-design.md).
//!
//! Functions here take the time zone as a parameter, so tests can try places where the clocks
//! change.

mod clock;
mod free_time;
mod preferences;

pub use free_time::{Commitments, FreeDay, free_days};
pub use preferences::{Hours, Preferences, weekday};
