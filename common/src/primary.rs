//! Whether this process is the primary server for scistarter.org.
//!
//! Until cutover, orrery is the primary: it sends the email, pushes to Constant
//! Contact, and so on, and hydra mirrors its data by sync. Anything hydra does
//! that reaches outside it would then happen twice, once from each. So a
//! process that is not the primary does all of its own work as usual, and
//! stops only at the point where the effect would leave hydra.
//!
//! A process is the primary when the file [`MARKER`] sits beside its
//! executable. The deploy actions write it once hydra is the primary, and
//! nothing else does. So the primary has to be named, and anything that has
//! not been named is safe: a build run where it was compiled, a test, a
//! binary copied somewhere else. The one way to get it wrong is for a
//! production server to lack the marker, and a process says which it is
//! when it starts ([`crate::shared::init`]).
//!
//! The databases a developer runs against are copies of production, with real
//! people in them, which is why it is this way round.

use std::{path::Path, sync::LazyLock};

/// The file whose presence beside a service's executable makes it the
/// primary.
pub const MARKER: &str = "hydra-primary";

static PRIMARY: LazyLock<bool> = LazyLock::new(|| {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(marked))
        .unwrap_or(false)
});

/// Whether this process is the primary server, and so performs effects that
/// reach outside hydra.
pub fn is_primary() -> bool {
    *PRIMARY
}

/// Whether `directory` holds the marker.
fn marked(directory: &Path) -> bool {
    directory.join(MARKER).is_file()
}

/// What a process says of itself when it starts.
pub(crate) fn announcement() -> String {
    if is_primary() {
        "This is the primary server for scistarter.org.".to_string()
    } else {
        format!(
            "This is not the primary server for scistarter.org: there is no {MARKER} beside \
             the executable. Effects that would reach outside hydra are held back."
        )
    }
}

/// Who keeps the rows that a snapshot sync copies from orrery's admin into
/// a table hydra's own admin also adds to: signup tag grants, Link Tokens,
/// Zooniverse projects. Such a copy carries orrery's row id; a row made here
/// carries none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKeeper {
    /// Until cutover. A copy is listed here but not changed or deleted here:
    /// the next snapshot would undo it, and nothing hydra did with it would
    /// reach orrery, which is the one serving the public.
    Orrery,

    /// After cutover. The syncs stop, and a copy is hydra's like any other
    /// row.
    Hydra,
}

impl CopyKeeper {
    /// Who keeps the copies for this process: hydra, if it is the primary.
    pub fn now() -> CopyKeeper {
        if is_primary() {
            CopyKeeper::Hydra
        } else {
            CopyKeeper::Orrery
        }
    }

    /// Whether orrery keeps the copies, and so whether the snapshot syncs
    /// that make them run.
    pub const fn orrery_keeps_copies(self) -> bool {
        matches!(self, CopyKeeper::Orrery)
    }

    /// Whether the row whose orrery id is `orrery_id` is a copy orrery keeps.
    pub const fn orrery_owns(self, orrery_id: Option<i64>) -> bool {
        self.orrery_keeps_copies() && orrery_id.is_some()
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn only_a_directory_holding_the_marker_is_marked() {
        let directory = tempfile::tempdir().unwrap();
        check!(!marked(directory.path()));

        std::fs::create_dir(directory.path().join(MARKER)).unwrap();
        check!(
            !marked(directory.path()),
            "a directory of that name is not the marker"
        );
        std::fs::remove_dir(directory.path().join(MARKER)).unwrap();

        std::fs::write(directory.path().join(MARKER), "").unwrap();
        check!(marked(directory.path()));
    }

    #[test]
    fn a_test_is_never_the_primary() {
        check!(!is_primary());
        check!(CopyKeeper::now() == CopyKeeper::Orrery);
    }
}
