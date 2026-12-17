//! A project's Participant Manager: who has joined or saved the project, for
//! the people who manage it, as orrery's Volunteer Manager listed them.
//!
//! The user service holds the roster and the stars managers put on it, the
//! log service what each participant has contributed, and the forum service
//! when the project last wrote to each of them.

use serde::{Deserialize, Serialize};
use ulid::Ulid;

/// How someone came to be on a project's roster. Someone who has both
/// joined and saved it is listed once, as having joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParticipantKind {
    Joined,
    Saved,
}

impl ParticipantKind {
    pub const ALL: [ParticipantKind; 2] = [ParticipantKind::Joined, ParticipantKind::Saved];

    pub fn key(self) -> &'static str {
        match self {
            ParticipantKind::Joined => "joined",
            ParticipantKind::Saved => "saved",
        }
    }

    pub fn from_key(key: &str) -> Option<ParticipantKind> {
        ParticipantKind::ALL
            .into_iter()
            .find(|kind| kind.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            ParticipantKind::Joined => "Joined",
            ParticipantKind::Saved => "Saved",
        }
    }
}

/// Which of a project's roster are listed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterFilters {
    /// Only those who came this way, or everyone.
    pub kind: Option<ParticipantKind>,
    /// Only the starred, or only the unstarred, or everyone.
    pub starred: Option<bool>,
    /// Only those whose name or handle contains this, or whose orrery
    /// number (`#1234`) or whole id (in any case) it is; empty for
    /// everyone.
    pub search: String,
}

/// What the user service can sort a roster by: what it holds of each
/// participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RosterSort {
    Name,
    Kind,
    Since,
    Consent,
    Starred,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortOrder {
    Ascending,
    Descending,
}

impl SortOrder {
    pub fn key(self) -> &'static str {
        match self {
            SortOrder::Ascending => "ascending",
            SortOrder::Descending => "descending",
        }
    }

    pub fn reversed(self) -> SortOrder {
        match self {
            SortOrder::Ascending => SortOrder::Descending,
            SortOrder::Descending => SortOrder::Ascending,
        }
    }
}

/// `user.roster.list`: one page of a project's roster, as `filters` list
/// it, by `sort` in `order`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterRequest {
    pub project_id: Ulid,
    pub filters: RosterFilters,
    pub sort: RosterSort,
    pub order: SortOrder,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterResponse {
    /// How many match, on every page.
    pub total: u32,
    pub participants: Vec<Participant>,
}

/// One person on a project's roster.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Participant {
    pub user_id: Ulid,
    pub kind: ParticipantKind,
    pub name: String,
    /// When they joined or saved the project.
    pub since: String,
    /// When their save last changed, or, for someone who joined, when they
    /// joined.
    pub activity: String,
    pub starred: bool,
    /// When they last agreed to the project's consent statement.
    pub consented: Option<String>,
}

/// `user.roster.matching`: one page of everyone on a project's roster that
/// `filters` lists, by `user_id`, after `after`. A page shorter than
/// `limit` is the last.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterMatchingRequest {
    pub project_id: Ulid,
    pub filters: RosterFilters,
    pub after: Option<Ulid>,
    pub limit: u32,
}

/// Someone `user.roster.matching` lists: enough to sort them by what other
/// services hold of them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterEntry {
    pub user_id: Ulid,
    pub kind: ParticipantKind,
    /// As [`Participant::activity`].
    pub activity: String,
}

/// `user.roster.star`: star or unstar someone on a project's roster.
/// Answered with whether they are on it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StarRequest {
    pub project_id: Ulid,
    pub user_id: Ulid,
    pub kind: ParticipantKind,
    pub starred: bool,
}

/// `user.roster.among`: those of `user_ids` who are on the project's roster,
/// as it lists them: the only people its managers may write to from it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RosterAmongRequest {
    pub project_id: Ulid,
    pub user_ids: Vec<Ulid>,
}

/// `user.roster.interested`: the members interested in a project, as its
/// page shows them: those who joined it, saved it, or are among `likers`,
/// whose accounts are public, unprotected, active, neither staff's nor a
/// test's, and have a handle. `sample` of them are named: a choice that's
/// the same on every visit and differs from project to project, never of
/// one whose handle is an email address, which naming them would show.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterestedRequest {
    pub project_id: Ulid,
    pub likers: Vec<Ulid>,
    pub sample: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interested {
    /// How many they are, those not named included.
    pub total: u64,
    pub sample: Vec<InterestedMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterestedMember {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    /// Their portrait, as stored; empty when they have none.
    pub image: String,
}

/// `log.project_participants`: what each of `user_ids` has contributed to
/// the project, as of now. Those who have contributed nothing are left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContributionsRequest {
    pub project_id: Ulid,
    pub user_ids: Vec<Ulid>,
}

/// `log.project_contributors`: one page of everyone who has contributed to
/// the project, as of now, by `user_id`, after `after`. A page shorter than
/// `limit` is the last.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContributorsRequest {
    pub project_id: Ulid,
    pub after: Option<Ulid>,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticipantContributions {
    pub user_id: Ulid,
    pub contributions: i64,
    /// When they last contributed, RFC 3339.
    pub last: String,
}

/// `forum.messaging.last_contacted`: when `from_id` last wrote to each of
/// `to_ids`. Those it never wrote to are left out.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastContactedRequest {
    pub from_id: Ulid,
    pub to_ids: Vec<Ulid>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LastContacted {
    pub user_id: Ulid,
    pub when: String,
}

/// `forum.messaging.contacted`: one page of everyone `from_id` has written
/// to, with when it last did, by `user_id`, after `after`. A page shorter
/// than `limit` is the last.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactedRequest {
    pub from_id: Ulid,
    pub after: Option<Ulid>,
    pub limit: u32,
}
