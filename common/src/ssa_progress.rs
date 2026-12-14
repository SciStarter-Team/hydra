//! How far NASA's Solar System Ambassadors have got through SciStarter's
//! trainings, the report shared with orrery at `/ssa-progress`, and the
//! staff page that loads NASA's rosters (`/ssa-progress/roster`).
//!
//! Every file under `ssa_progress/` is byte-identical to orrery's
//! `src/staff/ssa_progress/`, on top of the shared report kit
//! (`report_kit/`). Change both copies together; a `diff` of the two
//! directories should always come back empty. This file is hydra's own.
//!
//! The user service holds the rosters and the accounts, and reads the day
//! each matching account reached each milestone (`user.ssa.history`); the
//! log service counts what those accounts contributed to affiliate projects,
//! by day (`log.participation_by_users`); the user service also keeps a copy
//! of the Do NASA Science LIVE webinars from orrery's Zoom import, which it
//! hands over with the history; the frontend names those projects,
//! decides who may look, renders, and takes new rosters
//! (`user.ssa.load_roster`) once hydra keeps the roster.

pub mod chart;
pub mod dnsl;
pub mod page;
pub mod report;
pub mod roster;
pub mod upload;
