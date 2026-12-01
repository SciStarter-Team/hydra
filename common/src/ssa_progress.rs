//! How far NASA's Solar System Ambassadors have got through SciStarter's
//! trainings, the report shared with orrery at `/ssa-progress`.
//!
//! `report.rs`, `page.rs` and `page.html` are byte-identical to orrery's
//! `src/staff/ssa_progress/`, on top of the shared report kit
//! (`report_kit/`). Change both copies together; a `diff` of the two
//! directories should always come back empty.
//!
//! The user service, which holds the roster and the accounts, reads each
//! matching account's milestones (`user.ssa.progress`); the frontend decides
//! who may look and renders.

pub mod page;
pub mod report;
