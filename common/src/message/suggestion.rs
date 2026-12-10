//! Edits members suggest to a page they can't edit themselves, which staff
//! read and mark handled, as orrery keeps them (`frontend.Suggestion`).
//! user-service keeps them (`user.suggestions.*`), those made here and,
//! until cutover, copies of orrery's; the frontend takes them from the page
//! and shows them to staff.

use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::timestring::TimeString;

/// What kind of page a suggestion is about.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    strum::Display,
    strum::EnumString,
    strum::AsRefStr,
)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    Project,
}

/// A suggestion as a member sends it (`user.suggestions.create`), which
/// answers with its id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestionCreate {
    pub user_id: Ulid,
    pub kind: SuggestionKind,

    /// The id of the page it's about.
    pub about: Ulid,

    /// The name and address the member gave to be answered at.
    pub name: String,
    pub email: String,

    /// The dialog it was written in, as orrery keeps it.
    pub title: String,
    pub text: String,
}

/// A suggestion, as staff read it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Suggestion {
    pub suggestion_id: Ulid,
    pub when: TimeString,
    pub origin: SuggestionOrigin,
    pub name: String,
    pub email: String,
    pub title: String,
    pub text: String,
    pub handled: bool,
    pub staff_notes: String,
}

/// Where a suggestion was made, which says who made it and what it's about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SuggestionOrigin {
    /// Made here, by the account `user_id`, about the page `about`, which
    /// is a `kind`.
    Hydra {
        user_id: Ulid,
        kind: SuggestionKind,
        about: Ulid,
    },

    /// Copied from orrery's suggestion `orrery_id`, which orrery keeps no
    /// account with. Its `kind` and `about` are as orrery's page sent them:
    /// a kind of "project" or "tool" is about that page's slug; others,
    /// such as "web form", name what they're about in words of their own.
    Orrery {
        orrery_id: i32,
        kind: String,
        about: String,
    },
}

impl SuggestionOrigin {
    /// Orrery's id for the suggestion, if it's a copy of one of orrery's.
    pub fn orrery_id(&self) -> Option<i32> {
        match self {
            SuggestionOrigin::Hydra { .. } => None,
            SuggestionOrigin::Orrery { orrery_id, .. } => Some(*orrery_id),
        }
    }
}

/// Which suggestions staff ask for (`user.suggestions.list`): newest first,
/// at most `limit` of them, the handled ones too or not.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestionList {
    pub include_handled: bool,
    pub limit: u32,
}

/// What staff make of a suggestion (`user.suggestions.update`), which
/// answers with a [`SuggestionUpdated`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SuggestionUpdate {
    pub suggestion_id: Ulid,
    pub handled: bool,
    pub staff_notes: String,
}

/// What came of a [`SuggestionUpdate`]: the suggestion as it is now.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SuggestionUpdated {
    Updated(Suggestion),

    /// Left as it was: a copy of one of orrery's, which orrery keeps until
    /// cutover (`CopyKeeper`), and which staff mark handled there.
    KeptByOrrery(Suggestion),
}
