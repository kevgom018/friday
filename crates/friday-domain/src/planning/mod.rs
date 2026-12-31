//! The **planner**: when to do the work that has to be done, around everything else in the
//! user's days. All of it is plain arithmetic: the model never picks a time
//! (docs/decisions/0010-planner-design.md).
//!
//! Functions here take the time zone as a parameter, so tests can try places where the clocks
//! change.

mod clock;
mod copy;
mod draft;
mod free_time;
mod plan;
mod preferences;
mod review;
mod scheduler;
mod suggest;

pub use copy::{
    BlockCopy, CalendarCopy, CopyStatus, Entry, Leftover, QuestionId, Removal, Seen, Watch, Write, WriteKind,
    copied_block, copy_note, is_retired_title, retired_title,
};
pub use draft::{Clash, Draft, Situation, Todo};
pub use free_time::{Commitments, FreeDay, free_days};
pub use plan::{
    Block, BlockChange, BlockEdit, BlockId, BlockStatus, Later, Limits, Plan, PlanRepository, Proposal, ProposalEdit,
    ProposalId, ProposalStatus, TaskChange, after,
};
pub use preferences::{Hours, Preferences, weekday};
pub use review::{Review, is_exam, night_of};
pub use scheduler::{Placed, Placement, Shortage, Work, place};
pub use suggest::{NewTask, Step, Suggestion, Target};
