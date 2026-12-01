//! What a search lists: projects or events, by the tables and columns it
//! reads for each.

/// Where a search finds what it reads, for one kind of thing listed, so that
/// projects and events are narrowed by the same code: an exchange's listing
/// rules, and the finders' place filters. Orrery's exchange and finder share
/// their `Catalogue` the same way.
///
/// Every field is a fixed piece of SQL, never anything a visitor sent.
pub struct Catalogue {
    /// The query's alias for the listed row, whose `exchange`, `origin`,
    /// `name`, `location_type`, `regions` and `point` the rules read.
    pub row: &'static str,

    /// The listed row's id column, qualified by `row`.
    pub id: &'static str,

    /// The table of its tags, and that table's column naming it.
    pub tags: &'static str,
    pub tags_owner: &'static str,

    /// The cache of the regions it falls in, and that table's column naming
    /// it; see [`crate::region`].
    pub regions: &'static str,
    pub regions_owner: &'static str,

    /// Whether what is listed picks activities, as projects do and events
    /// do not.
    pub has_activities: bool,
}

pub const PROJECTS: Catalogue = Catalogue {
    row: "p",
    id: "p.project_id",
    tags: "project_tags",
    tags_owner: "project_id",
    regions: "project_regions",
    regions_owner: "project_id",
    has_activities: true,
};

pub const EVENTS: Catalogue = Catalogue {
    row: "ev",
    id: "ev.event_id",
    tags: "event_tags",
    tags_owner: "event_id",
    regions: "event_regions",
    regions_owner: "event_id",
    has_activities: false,
};
