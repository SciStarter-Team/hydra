//! Where, when and how people take part in a project, as the project form
//! asks it: orrery's `orrery/core/where_and_how.py` (core 0329), whose rules
//! this mirrors exactly.
//!
//! The answers:
//!
//! - how people take part, any of the [`Way`]s: online, at home offline,
//!   outdoors on their own, at a specific place or event;
//! - for a project done at home or at a place, whether people will be
//!   outside ([`Outside`]);
//! - when people can take part ([`When`]), and for one in season, which
//!   [`Months`];
//! - for a project open in certain countries, which (`countries`, ISO
//!   3166-1 alpha-2 codes).
//!
//! Older fields say part of this their own way, and everything that reads
//! them still does: whether a project is virtual (`entirely_online`),
//! whether it can be done indoors or outdoors, the activity "At home", and
//! the area (`location_type`, `regions`, `regions_description`). They're
//! kept saying what the answers say ([`derived`]). A save that sends only
//! older fields (the API, or orrery's feed before it sends the answers)
//! makes the answers say what they now say, as nearly as they can
//! ([`inferred`]). [`reconcile`] does both after a save: whichever side the
//! save spoke to wins, and the other is made to agree with it.

use std::collections::{BTreeSet, HashSet};

use anyhow::Error;
use common::shared::db;
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::{
    choice::{ChoiceLists, OrreryValue},
    peering::LoadStorePeered,
    project::{
        all::ProjectAll,
        field::ProjectFieldType,
        field_source::FieldSource,
        location::{AT_AN_ADDRESS, IN_A_RANGE},
    },
};

/// A way of taking part, any number of which a project may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Way {
    Online,
    AtHome,
    Outdoors,
    AtAPlace,
}

impl Way {
    /// Every way, in the form's order.
    pub const ALL: [Way; 4] = [Way::Online, Way::AtHome, Way::Outdoors, Way::AtAPlace];

    /// The field it's saved, sent and submitted as.
    pub const fn key(self) -> &'static str {
        match self {
            Way::Online => "take_part_online",
            Way::AtHome => "take_part_at_home",
            Way::Outdoors => "take_part_outdoors",
            Way::AtAPlace => "take_part_at_a_place",
        }
    }

    pub fn named(key: &str) -> Option<Way> {
        Way::ALL.into_iter().find(|way| way.key() == key)
    }

    /// What the form calls it.
    pub const fn label(self) -> &'static str {
        match self {
            Way::Online => "Online",
            Way::AtHome => "At home, offline",
            Way::Outdoors => "Outdoors on their own",
            Way::AtAPlace => "At a specific place or event",
        }
    }

    /// What it means, under it.
    pub const fn note(self) -> &'static str {
        match self {
            Way::Online => "On a computer or phone, with no travel.",
            Way::AtHome => "In the yard, at a window, in the kitchen, or with a backyard gauge.",
            Way::Outdoors => "Wherever they are, within the project's area.",
            Way::AtAPlace => "A site, trip or session people go to.",
        }
    }

    /// What the project's page calls it, to someone who'd take part.
    pub const fn shown(self) -> &'static str {
        match self {
            Way::Online => "Online",
            Way::AtHome => "At home",
            Way::Outdoors => "Outdoors on your own",
            Way::AtAPlace => "At a specific place or event",
        }
    }

    /// Whether being outside is a question for a project taken part in
    /// this way: it is at home and at a place, and settled online (inside)
    /// and outdoors on one's own (outside).
    pub const fn asks_outside(self) -> bool {
        matches!(self, Way::AtHome | Way::AtAPlace)
    }
}

/// Whether people will be outside, for a project done at home or at a
/// place (`take_part_outside`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Outside {
    Yes,
    SomeOfTheTime,
    No,
}

impl Outside {
    pub const ALL: [Outside; 3] = [Outside::Yes, Outside::SomeOfTheTime, Outside::No];

    /// What it's saved and sent as.
    pub const fn key(self) -> &'static str {
        match self {
            Outside::Yes => "yes",
            Outside::SomeOfTheTime => "some",
            Outside::No => "no",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Outside::Yes => "Yes",
            Outside::SomeOfTheTime => "Some of the time",
            Outside::No => "No",
        }
    }

    /// The answer saved as `key`; `None` for "" or anything else.
    pub fn from_key(key: &str) -> Option<Outside> {
        Outside::ALL.into_iter().find(|answer| answer.key() == key)
    }

    /// The setting it makes taking part, as the project's page says it:
    /// "Outdoors".
    pub const fn setting(self) -> &'static str {
        match self {
            Outside::Yes => "Outdoors",
            Outside::SomeOfTheTime => "Indoors and outdoors",
            Outside::No => "Indoors",
        }
    }
}

/// When people can take part (`take_part_when`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum When {
    Anytime,
    Schedule,
    Season,
    Nature,
}

impl When {
    pub const ALL: [When; 4] = [When::Anytime, When::Schedule, When::Season, When::Nature];

    /// What it's saved and sent as.
    pub const fn key(self) -> &'static str {
        match self {
            When::Anytime => "anytime",
            When::Schedule => "schedule",
            When::Season => "season",
            When::Nature => "nature",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            When::Anytime => "Anytime",
            When::Schedule => "On a schedule",
            When::Season => "In season",
            When::Nature => "When nature allows it",
        }
    }

    /// What it means, under it on the form.
    pub const fn note(self) -> &'static str {
        match self {
            When::Anytime => "Whenever people like, all year.",
            When::Schedule => "At set times, such as weekly counts or a yearly event.",
            When::Season => "In certain months of the year.",
            When::Nature => "When it happens: king tides, storms, migration, blooms.",
        }
    }

    /// The answer saved as `key`; `None` for "" (not answered yet) or
    /// anything else.
    pub fn from_key(key: &str) -> Option<When> {
        When::ALL.into_iter().find(|answer| answer.key() == key)
    }
}

/// What an optional answer is saved as: its key, or "" for none.
pub fn key_of<T>(answer: Option<T>, key: fn(T) -> &'static str) -> &'static str {
    answer.map_or("", key)
}

/// The months, in their order, which "In season" picks from.
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The months a project is in season (`take_part_months`), 1 to 12: a set,
/// saved as their numbers joined by commas, in order ("4,5,6").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Months(u16);

impl Months {
    /// The months numbered among `numbers`; any number that isn't a month
    /// is left out.
    pub fn of(numbers: impl IntoIterator<Item = i64>) -> Months {
        Months(
            numbers
                .into_iter()
                .filter(|number| (1..=12).contains(number))
                .fold(0, |bits, number| bits | 1 << (number - 1)),
        )
    }

    /// The months saved as `saved`.
    pub fn from_saved(saved: &str) -> Months {
        Months::of(saved.split(',').filter_map(|part| part.trim().parse().ok()))
    }

    /// The months as they're saved.
    pub fn saved(self) -> String {
        self.numbers()
            .map(|number| number.to_string())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// Their numbers, in order.
    pub fn numbers(self) -> impl Iterator<Item = u8> {
        (1..=12u8).filter(move |number| self.contains(*number))
    }

    pub fn contains(self, number: u8) -> bool {
        (1..=12).contains(&number) && self.0 & (1 << (number - 1)) != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The months as runs: "April to December", "June", "November to
    /// February" (across the new year), "March to April and September to
    /// October"; "all year" for every month.
    pub fn said(self) -> String {
        let chosen: [bool; 12] = std::array::from_fn(|index| self.contains(index as u8 + 1));
        if chosen.iter().all(|on| *on) {
            return "all year".into();
        }
        // Runs start after a month not chosen, so one across the new year is
        // found whole.
        let Some(gap) = chosen.iter().position(|on| !on) else {
            return String::new();
        };
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for step in 1..=12 {
            let month = (gap + step) % 12;
            if !chosen[month] {
                continue;
            }
            match runs.last_mut() {
                Some((_, end)) if (*end + 1) % 12 == month => *end = month,
                _ => runs.push((month, month)),
            }
        }
        runs.sort_by_key(|(start, _)| *start);
        let said: Vec<String> = runs
            .iter()
            .map(|(start, end)| {
                if start == end {
                    MONTHS[*start].to_owned()
                } else {
                    format!("{} to {}", MONTHS[*start], MONTHS[*end])
                }
            })
            .collect();
        match said.as_slice() {
            [] => String::new(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    }
}

/// Countries' codes as they're saved: joined by commas, in their order.
pub fn countries_saved(codes: &[String]) -> String {
    codes.join(",")
}

/// The codes saved as `saved`.
pub fn countries_from_saved(saved: &str) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for code in saved.split(',') {
        let code = code.trim().to_ascii_uppercase();
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// How people take part, and whether they'll be outside.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ways {
    pub online: bool,
    pub at_home: bool,
    pub outdoors: bool,
    pub at_a_place: bool,
    pub outside: Option<Outside>,
}

impl Ways {
    /// The ways `project` has answered.
    pub fn of(project: &ProjectAll) -> Ways {
        Ways {
            online: project.take_part_online,
            at_home: project.take_part_at_home,
            outdoors: project.take_part_outdoors,
            at_a_place: project.take_part_at_a_place,
            outside: project.take_part_outside,
        }
    }

    /// The ways `chosen`, with `outside`, as a form or a page has them.
    pub fn chosen(chosen: impl IntoIterator<Item = Way>, outside: Option<Outside>) -> Ways {
        let mut ways = Ways {
            outside,
            ..Ways::default()
        };
        for way in chosen {
            *ways.flag(way) = true;
        }
        ways
    }

    fn flag(&mut self, way: Way) -> &mut bool {
        match way {
            Way::Online => &mut self.online,
            Way::AtHome => &mut self.at_home,
            Way::Outdoors => &mut self.outdoors,
            Way::AtAPlace => &mut self.at_a_place,
        }
    }

    pub fn has(self, way: Way) -> bool {
        match way {
            Way::Online => self.online,
            Way::AtHome => self.at_home,
            Way::Outdoors => self.outdoors,
            Way::AtAPlace => self.at_a_place,
        }
    }

    /// The ways taken, in the form's order.
    pub fn ways(self) -> Vec<Way> {
        Way::ALL.into_iter().filter(|way| self.has(*way)).collect()
    }

    /// Whether being outside is a question: it is for a project done at
    /// home or at a place, and settled for one done online (inside) or
    /// outdoors on one's own (outside).
    pub fn asks_outside(self) -> bool {
        self.at_home || self.at_a_place
    }

    /// Saves them on `project`; the names of the fields that changed.
    fn apply_to(self, project: &mut ProjectAll, changed: &mut BTreeSet<&'static str>) {
        set(
            &mut project.take_part_online,
            self.online,
            Way::Online.key(),
            changed,
        );
        set(
            &mut project.take_part_at_home,
            self.at_home,
            Way::AtHome.key(),
            changed,
        );
        set(
            &mut project.take_part_outdoors,
            self.outdoors,
            Way::Outdoors.key(),
            changed,
        );
        set(
            &mut project.take_part_at_a_place,
            self.at_a_place,
            Way::AtAPlace.key(),
            changed,
        );
        set(
            &mut project.take_part_outside,
            self.outside,
            OUTSIDE,
            changed,
        );
    }
}

/// What the older fields say of how people take part.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Older {
    pub entirely_online: bool,
    pub indoors: bool,
    pub outdoors: bool,

    /// Whether it has the activity "At home".
    pub at_home: bool,

    /// Whether it's at an address, which the area says, not the answers:
    /// [`derived`] leaves it false, and [`Older::disagrees`] ignores it.
    pub at_an_address: bool,
}

impl Older {
    /// The fields the answers say too ([`derived`]), each by its name, in
    /// orrery's `DERIVED` order.
    fn derived_fields(self) -> [(&'static str, bool); 4] {
        [
            ("entirely_online", self.entirely_online),
            ("indoors", self.indoors),
            ("outdoors", self.outdoors),
            ("at_home", self.at_home),
        ]
    }

    /// Whether `self`, what the answers say ([`derived`]), says something
    /// other than `older` does. Whether a project is at an address isn't
    /// the answers' to say.
    fn disagrees(self, older: Older) -> bool {
        self.derived_fields() != older.derived_fields()
    }
}

/// The older fields' [`Older`] as `ways` has it.
///
/// A project is virtual when online is the only way to take part. It can be
/// done indoors when it can be done online, or at home or at a place without
/// (always) being outside; outdoors when people go out on their own, or are
/// outside (some of the time) at home or at a place. Whether it's at an
/// address is the area's to say, and isn't changed.
pub fn derived(ways: Ways) -> Older {
    let elsewhere = ways.at_home || ways.outdoors || ways.at_a_place;
    let asked = ways.asks_outside();
    Older {
        entirely_online: ways.online && !elsewhere,
        indoors: ways.online
            || (asked && matches!(ways.outside, Some(Outside::No | Outside::SomeOfTheTime))),
        outdoors: ways.outdoors
            || (asked && matches!(ways.outside, Some(Outside::Yes | Outside::SomeOfTheTime))),
        at_home: ways.at_home,
        at_an_address: false,
    }
}

/// The [`Ways`] the older fields say, as nearly as they can.
///
/// A project at an address is done at a place, and outdoors there if it says
/// outdoors; anywhere else, saying outdoors means people go out on their own.
/// A virtual project is done online. Whether people at home or at a place
/// will be outside is read from indoors and outdoors.
pub fn inferred(older: Older) -> Ways {
    let at_an_address = older.at_an_address;
    let ways = Ways {
        online: older.entirely_online,
        at_home: older.at_home,
        outdoors: older.outdoors && !at_an_address,
        at_a_place: at_an_address,
        outside: None,
    };
    if !ways.asks_outside() {
        return ways;
    }
    Ways {
        outside: match (older.indoors, older.outdoors) {
            (true, true) => Some(Outside::SomeOfTheTime),
            (false, true) => Some(Outside::Yes),
            (true, false) => Some(Outside::No),
            (false, false) => None,
        },
        ..ways
    }
}

/// The answers nearest `ways` that say what the older fields changed from
/// `before` to `now` say: orrery's `adjusted`.
///
/// The older fields can't say everything the answers can: a project done
/// online and outdoors isn't "entirely online", so [`inferred`] from them
/// alone would lose its being online. So of every answer, the one chosen
/// says what each changed field now says (as nearly as any can), then is
/// the fewest steps from `ways` (a way taken off or added is two steps, a
/// different answer to being outside one), then says what the fields left
/// alone say, then is the fewest steps from what they'd be [`inferred`] as;
/// of answers alike in all that, the first ([`every_answer`]). A project
/// moved to an address is done at a place. One with no ways yet has nothing
/// to stay near, and takes [`inferred`].
pub fn adjusted(ways: Ways, before: Older, now: Older) -> Ways {
    let best = inferred(now);
    if ways.ways().is_empty() {
        return best;
    }
    let was = before.derived_fields();
    let is = now.derived_fields();
    let to_a_place = now.at_an_address && !before.at_an_address;
    // The fields `candidate` says otherwise than `now` does, of those that
    // changed (`changed`) or of those that didn't.
    let missed = |candidate: Ways, changed: bool| {
        derived(candidate)
            .derived_fields()
            .iter()
            .zip(is.iter().zip(was.iter()))
            .filter(|((_, said), ((_, now), (_, before)))| {
                (now != before) == changed && said != now
            })
            .count()
    };
    let steps = |candidate: Ways, other: Ways| {
        let moved = Way::ALL
            .into_iter()
            .filter(|way| candidate.has(*way) != other.has(*way))
            .count();
        let outside = other.outside.filter(|_| other.asks_outside());
        2 * moved + usize::from(candidate.outside != outside)
    };
    every_answer()
        .enumerate()
        .min_by_key(|(order, candidate)| {
            (
                missed(*candidate, true) + usize::from(to_a_place && !candidate.at_a_place),
                steps(*candidate, ways),
                missed(*candidate, false),
                steps(*candidate, best),
                *order,
            )
        })
        .map(|(_, candidate)| candidate)
        .unwrap_or(best)
}

/// Every answer there is to how people take part, and to being outside
/// where it's asked, in orrery's order: the ways as binary counting over
/// (online, at home, outdoors, at a place), the last fastest; each with no
/// answer to being outside, then yes, some of the time and no.
fn every_answer() -> impl Iterator<Item = Ways> {
    (0..16_u8).flat_map(|bits| {
        let ways = Ways {
            online: bits & 0b1000 != 0,
            at_home: bits & 0b0100 != 0,
            outdoors: bits & 0b0010 != 0,
            at_a_place: bits & 0b0001 != 0,
            outside: None,
        };
        let outsides: &[Option<Outside>] = if ways.asks_outside() {
            &[
                None,
                Some(Outside::Yes),
                Some(Outside::SomeOfTheTime),
                Some(Outside::No),
            ]
        } else {
            &[None]
        };
        outsides.iter().map(move |outside| Ways {
            outside: *outside,
            ..ways
        })
    })
}

/// The field naming whether people will be outside.
const OUTSIDE: &str = "take_part_outside";

/// The field naming the countries.
pub const COUNTRIES: &str = "countries";

/// The fields that say where and how people take part, which a save that
/// writes one field alone ([`reconcile_stored`]) may have to bring into
/// agreement: the answers, and the older fields with the area.
const SAID_BY: [&str; 12] = [
    Way::Online.key(),
    Way::AtHome.key(),
    Way::Outdoors.key(),
    Way::AtAPlace.key(),
    OUTSIDE,
    COUNTRIES,
    "entirely_online",
    "indoors",
    "outdoors",
    "activities",
    "location_type",
    "regions",
];

/// What a project says of where and how people take part at one moment:
/// its answers, what its older fields say, and its area. A save's
/// [`reconcile`] compares the one from before it with the one after.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub ways: Ways,
    pub countries: Vec<String>,
    pub older: Older,
    pub location_type: String,
    pub regions: Option<String>,
}

impl Said {
    /// What `project` says now, the activity "At home" being the one whose
    /// slug is `at_home` ([`at_home_slug`]). A project not yet saved says
    /// nothing: [`Said::default`].
    pub fn of(project: &ProjectAll, at_home: Option<&str>) -> Said {
        Said {
            ways: Ways::of(project),
            countries: project.countries.clone(),
            older: older_of(project, at_home),
            location_type: project.location_type.clone(),
            regions: project.regions.clone(),
        }
    }

    fn answers(&self) -> (Ways, &[String]) {
        (self.ways, &self.countries)
    }

    /// Whether `other` has the same area: the same kind of place, and the
    /// same shape, however it's written (GeoJSON or EWKT).
    async fn same_area(&self, other: &Said) -> Result<bool, Error> {
        if self.location_type != other.location_type {
            return Ok(false);
        }
        let (a, b) = match (&self.regions, &other.regions) {
            (None, None) => return Ok(true),
            (Some(a), Some(b)) if a == b => return Ok(true),
            (Some(a), Some(b)) => (a, b),
            _ => return Ok(false),
        };
        let same: Option<bool> = sqlx::query_scalar(
            "SELECT Equals(a, b) FROM (SELECT
               CASE WHEN substr(?1, 1, 1) = '{' THEN SetSRID(GeomFromGeoJSON(?1), 4326)
                    ELSE GeomFromEWKT(?1) END AS a,
               CASE WHEN substr(?2, 1, 1) = '{' THEN SetSRID(GeomFromGeoJSON(?2), 4326)
                    ELSE GeomFromEWKT(?2) END AS b)",
        )
        .bind(a)
        .bind(b)
        .fetch_one(db())
        .await?;
        Ok(same.unwrap_or(false))
    }
}

/// The slug of the activity "At home", if `lists` have it.
pub fn at_home_slug(lists: &ChoiceLists) -> Option<&str> {
    OrreryValue::AT_HOME
        .among(lists)
        .map(|value| value.slug.as_str())
}

/// The slug of the activity "At home", if the stored lists have it, for a
/// save that hasn't loaded them.
async fn stored_at_home_slug() -> Result<Option<String>, Error> {
    Ok(OrreryValue::AT_HOME.find().await?.map(|value| value.slug))
}

/// Brings `project`'s answers and older fields into agreement after a save,
/// from what it said `before` ([`Said::of`], taken before the save changed
/// anything), the activity "At home" being the one whose slug is `at_home`;
/// the names of the fields it changes in doing so. Only the countries'
/// area, and whether the area is still theirs, are looked up.
///
/// A save may send back what it didn't change (the project form sends every
/// field, and the API whatever a partner keeps), so what it changed decides,
/// not what it sent. When the answers changed, the older fields are made to
/// say what they say, and countries newly chosen are the area, theirs. When
/// only older fields changed (or whether it's at an address), and they no
/// longer say what the answers do, the answers become the nearest that say
/// what they now say ([`adjusted`]); an area changed from the
/// countries' is no longer theirs. A save that changed neither leaves both
/// alone.
pub async fn reconcile(
    project: &mut ProjectAll,
    before: &Said,
    at_home: Option<&str>,
) -> Result<BTreeSet<&'static str>, Error> {
    let now = Said::of(project, at_home);
    let mut changed = BTreeSet::new();

    if now.answers() != before.answers() {
        apply_older(project, derived(now.ways), at_home, &mut changed);
        if !now.countries.is_empty()
            && now.countries != before.countries
            && let Some(area) = CountryArea::of(&now.countries).await?
        {
            set(
                &mut project.location_type,
                IN_A_RANGE.to_owned(),
                "location_type",
                &mut changed,
            );
            set(
                &mut project.regions,
                Some(area.shape),
                "regions",
                &mut changed,
            );
            set(
                &mut project.regions_description,
                area.name,
                "regions_description",
                &mut changed,
            );
        }
    } else {
        if now.older != before.older && derived(now.ways).disagrees(now.older) {
            adjusted(now.ways, before.older, now.older).apply_to(project, &mut changed);
        }
        if !now.countries.is_empty() && !now.same_area(before).await? {
            set(&mut project.countries, Vec::new(), COUNTRIES, &mut changed);
        }
    }
    Ok(changed)
}

/// What the stored project `project_id` says ([`Said::of`]) before its
/// field `key` alone is saved, for [`reconcile_stored`]; `None` when that
/// field says nothing of where and how people take part.
pub async fn said_before_saving(project_id: Ulid, key: &str) -> Result<Option<Said>, Error> {
    if !SAID_BY.contains(&key) {
        return Ok(None);
    }
    let at_home = stored_at_home_slug().await?;
    Ok(Some(Said::of(
        &ProjectAll::load(project_id).await?,
        at_home.as_deref(),
    )))
}

/// Brings the stored project `project_id`'s answers and older fields into
/// agreement after one field alone was saved from `source`, as the admin's
/// raw editor saves one, from what it said `before`
/// ([`said_before_saving`]): what that changes is saved from `source` too,
/// and nothing else is taken as its.
pub async fn reconcile_stored(
    project_id: Ulid,
    before: &Said,
    source: FieldSource,
) -> Result<(), Error> {
    let mut project = ProjectAll::load(project_id).await?;
    let at_home = stored_at_home_slug().await?;
    let changed = reconcile(&mut project, before, at_home.as_deref()).await?;
    if changed.is_empty() {
        return Ok(());
    }
    let changed: HashSet<ProjectFieldType> = changed
        .iter()
        .filter_map(|key| ProjectFieldType::from_name(key))
        .collect();
    project.keep_sources_except(&changed).await?;
    project.update_source = Some(source);
    project.store().await?;
    Ok(())
}

/// Answers `project` from what its older fields say, as orrery's core 0329
/// answered every project it had (and this frontend's migration
/// `take_part` did): the ways [`inferred`], `at_home` saying whether it has
/// the activity "At home"; anytime if it's on demand, and otherwise not yet
/// answered; and no countries. What orrery's feed does while it doesn't yet
/// send the answers.
pub fn answer_from_older(project: &mut ProjectAll, at_home: bool) {
    let older = Older {
        entirely_online: project.entirely_online,
        indoors: project.indoors,
        outdoors: project.outdoors,
        at_home,
        at_an_address: project.location_type == AT_AN_ADDRESS,
    };
    inferred(older).apply_to(project, &mut BTreeSet::new());
    project.take_part_when = project.on_demand.then_some(When::Anytime);
    project.take_part_months = Months::default();
    project.countries = Vec::new();
}

/// Sets `field` to `value`, noting `key` in `changed` if it differs.
fn set<T: PartialEq>(
    field: &mut T,
    value: T,
    key: &'static str,
    changed: &mut BTreeSet<&'static str>,
) {
    if *field != value {
        *field = value;
        changed.insert(key);
    }
}

/// What `project`'s older fields say, the activity "At home" being the one
/// whose slug is `at_home`, if the lists have it.
fn older_of(project: &ProjectAll, at_home: Option<&str>) -> Older {
    Older {
        entirely_online: project.entirely_online,
        indoors: project.indoors,
        outdoors: project.outdoors,
        at_home: at_home.is_some_and(|slug| project.activities.contains(slug)),
        at_an_address: project.location_type == AT_AN_ADDRESS,
    }
}

fn apply_older(
    project: &mut ProjectAll,
    older: Older,
    at_home: Option<&str>,
    changed: &mut BTreeSet<&'static str>,
) {
    set(
        &mut project.entirely_online,
        older.entirely_online,
        "entirely_online",
        changed,
    );
    set(&mut project.indoors, older.indoors, "indoors", changed);
    set(&mut project.outdoors, older.outdoors, "outdoors", changed);
    if let Some(slug) = at_home {
        let mut activities = project.activities.clone();
        if older.at_home {
            activities.insert(slug.to_owned());
        } else {
            activities.remove(slug);
        }
        set(&mut project.activities, activities, "activities", changed);
    }
}

/// A country, as Natural Earth has it ([`crate::admin_area`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Country {
    /// Its ISO 3166-1 alpha-2 code.
    pub code: String,
    pub name: String,
}

impl Country {
    /// Every country, by name: each by its own name, not its scattered
    /// territories', which share its code (Australia, not the Coral Sea
    /// Islands).
    pub async fn all() -> Result<Vec<Country>, Error> {
        // A bare column beside max() is taken from the row with the maximum.
        let rows: Vec<(String, String, f64)> = sqlx::query_as(
            "SELECT country_code, name, max(square_km) FROM admin_areas
             WHERE kind = 'country' AND country_code <> ''
             GROUP BY country_code ORDER BY name",
        )
        .fetch_all(db())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(code, name, _)| Country { code, name })
            .collect())
    }

    /// Of `codes`, those that name no country.
    pub async fn unknown(codes: &[String]) -> Result<Vec<String>, Error> {
        if codes.is_empty() {
            return Ok(Vec::new());
        }
        let known: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT country_code FROM admin_areas
             WHERE kind = 'country' AND country_code IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::to_string(codes)?)
        .fetch_all(db())
        .await?;
        Ok(codes
            .iter()
            .filter(|code| !known.contains(code))
            .cloned()
            .collect())
    }
}

/// The area some countries cover, and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountryArea {
    /// Their shapes, together, as a GeoJSON MultiPolygon.
    pub shape: String,

    /// Their names, in alphabetical order: "Canada, Mexico and the United
    /// States of America".
    pub name: String,
}

impl CountryArea {
    /// The area the countries `codes` cover; `None` when none of them is a
    /// country there's a shape for.
    pub async fn of(codes: &[String]) -> Result<Option<CountryArea>, Error> {
        let codes = serde_json::to_string(codes)?;
        let shape: Option<String> = sqlx::query_scalar(
            "SELECT AsGeoJSON(CastToMultiPolygon(GUnion(shape))) FROM admin_areas
             WHERE kind = 'country' AND country_code IN (SELECT value FROM json_each(?))",
        )
        .bind(&codes)
        .fetch_one(db())
        .await?;
        let Some(shape) = shape else {
            return Ok(None);
        };
        let names: Vec<(String, f64)> = sqlx::query_as(
            "SELECT name, max(square_km) FROM admin_areas
             WHERE kind = 'country' AND country_code IN (SELECT value FROM json_each(?))
             GROUP BY country_code ORDER BY name",
        )
        .bind(&codes)
        .fetch_all(db())
        .await?;
        let names: Vec<String> = names.into_iter().map(|(name, _)| name).collect();
        Ok(Some(CountryArea {
            shape,
            name: joined(&names),
        }))
    }
}

/// Names as a sentence lists them: "A", "A and B", "A, B and C".
pub fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// How and when people take part, as a project's page and its Markdown
/// tell it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TakingPart {
    pub ways: Ways,

    /// Whether it can be done indoors, and outdoors: what a project that
    /// doesn't yet say how people take part says instead.
    pub indoors: bool,
    pub outdoors: bool,

    pub when: Option<When>,
    pub months: Months,

    /// Anything else about timing (`participation_schedule`); empty when it
    /// doesn't say.
    pub timing_note: String,
}

impl TakingPart {
    /// What `project` says of it, its timing note being `timing_note`.
    pub fn of(project: &ProjectAll, timing_note: String) -> TakingPart {
        TakingPart {
            ways: Ways::of(project),
            indoors: project.indoors,
            outdoors: project.outdoors,
            when: project.take_part_when,
            months: project.take_part_months,
            timing_note,
        }
    }

    /// How people take part, in a line: "Online or outdoors on your own".
    /// One that doesn't say says whether it's done indoors or outdoors, if
    /// that.
    pub fn how(&self) -> Option<String> {
        let ways: Vec<&str> = self.ways.ways().into_iter().map(Way::shown).collect();
        if !ways.is_empty() {
            return Some(sentence_case(&or_list(&ways)));
        }
        match (self.indoors, self.outdoors) {
            (true, true) => Some("Indoors or outdoors".into()),
            (true, false) => Some("Indoors".into()),
            (false, true) => Some("Outdoors".into()),
            (false, false) => None,
        }
    }

    /// Whether it's done outside, as the setting it's done in, for a
    /// project done at home or at a place: "Outdoors".
    pub fn setting(&self) -> Option<&'static str> {
        if !self.ways.asks_outside() {
            return None;
        }
        self.ways.outside.map(Outside::setting)
    }

    /// When people can take part, in a line: "In season, April to
    /// December".
    pub fn when(&self) -> Option<String> {
        Some(match self.when? {
            When::Season if !self.months.is_empty() => {
                format!("In season, {}", self.months.said())
            }
            other => other.label().to_owned(),
        })
    }
}

/// `words` joined as a choice: "A", "A or b", "A, b, or c".
fn or_list(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [one, two] => format!("{one} or {}", lowercase_first(two)),
        [first, middle @ .., last] => {
            let mut said = vec![(*first).to_owned()];
            said.extend(middle.iter().map(|word| lowercase_first(word)));
            format!("{}, or {}", said.join(", "), lowercase_first(last))
        }
    }
}

/// A way's name in the middle of a line: "outdoors on your own".
fn lowercase_first(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn sentence_case(line: &str) -> String {
    let mut chars = line.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn ways(chosen: &[Way], outside: Option<Outside>) -> Ways {
        Ways::chosen(chosen.iter().copied(), outside)
    }

    #[test]
    fn the_older_fields_follow_the_answers() {
        check!(
            derived(ways(&[Way::Online], None))
                == Older {
                    entirely_online: true,
                    indoors: true,
                    outdoors: false,
                    at_home: false,
                    at_an_address: false,
                }
        );
        check!(
            derived(ways(&[Way::Online, Way::Outdoors], None))
                == Older {
                    entirely_online: false,
                    indoors: true,
                    outdoors: true,
                    at_home: false,
                    at_an_address: false,
                }
        );
        check!(
            derived(ways(&[Way::AtHome], Some(Outside::SomeOfTheTime)))
                == Older {
                    entirely_online: false,
                    indoors: true,
                    outdoors: true,
                    at_home: true,
                    at_an_address: false,
                }
        );
        check!(
            derived(ways(&[Way::AtAPlace], Some(Outside::Yes)))
                == Older {
                    entirely_online: false,
                    indoors: false,
                    outdoors: true,
                    at_home: false,
                    at_an_address: false,
                }
        );
        // Being outside is asked only at home or at a place.
        check!(derived(ways(&[Way::Outdoors], Some(Outside::No))).indoors == false);
    }

    #[test]
    fn the_answers_are_read_back_from_the_older_fields() {
        let older = |entirely_online, indoors, outdoors, at_home, at_an_address| Older {
            entirely_online,
            indoors,
            outdoors,
            at_home,
            at_an_address,
        };
        check!(inferred(older(true, true, false, false, false)) == ways(&[Way::Online], None));
        check!(inferred(older(false, false, true, false, false)) == ways(&[Way::Outdoors], None));
        check!(
            inferred(older(false, true, true, false, true))
                == ways(&[Way::AtAPlace], Some(Outside::SomeOfTheTime))
        );
        check!(
            inferred(older(false, true, false, true, false))
                == ways(&[Way::AtHome], Some(Outside::No))
        );
        check!(inferred(older(false, false, false, true, false)) == ways(&[Way::AtHome], None));
    }

    /// What `ways` says of the older fields, with `change` made to it.
    fn changed(ways: Ways, change: impl FnOnce(&mut Older)) -> (Older, Older) {
        let before = derived(ways);
        let mut now = before;
        change(&mut now);
        (before, now)
    }

    /// Orrery's `WhereAndHowDerivationTests` for `adjusted`.
    #[test]
    fn a_changed_older_field_moves_the_answers_as_little_as_it_can() {
        // Online and outdoors, no longer outdoors: still online.
        let was = ways(&[Way::Online, Way::Outdoors], None);
        let (before, now) = changed(was, |older| older.outdoors = false);
        check!(adjusted(was, before, now) == ways(&[Way::Online], None));

        // At home and outside, now indoors too: outside some of the time.
        let was = ways(&[Way::AtHome], Some(Outside::Yes));
        let (before, now) = changed(was, |older| older.indoors = true);
        check!(adjusted(was, before, now) == ways(&[Way::AtHome], Some(Outside::SomeOfTheTime)));

        // Entirely online now, and no longer at home or outdoors: online.
        let was = ways(&[Way::AtHome, Way::Outdoors], Some(Outside::Yes));
        let (before, now) = changed(was, |older| {
            older.entirely_online = true;
            older.indoors = true;
            older.outdoors = false;
            older.at_home = false;
        });
        check!(adjusted(was, before, now) == ways(&[Way::Online], None));

        // Moved to an address: done at a place.
        let was = ways(&[Way::Outdoors], None);
        let (before, now) = changed(was, |older| older.at_an_address = true);
        check!(adjusted(was, before, now).at_a_place);

        // At home and indoors, now outdoors too: a different answer to
        // being outside is one step, a way two.
        let was = ways(&[Way::AtHome], Some(Outside::No));
        let (before, now) = changed(was, |older| older.outdoors = true);
        check!(adjusted(was, before, now) == ways(&[Way::AtHome], Some(Outside::SomeOfTheTime)));
    }

    /// With no ways yet, there's nothing to stay near.
    #[test]
    fn a_project_with_no_ways_takes_what_the_older_fields_say() {
        for bits in 0..32_u8 {
            let now = Older {
                entirely_online: bits & 1 != 0,
                indoors: bits & 2 != 0,
                outdoors: bits & 4 != 0,
                at_home: bits & 8 != 0,
                at_an_address: bits & 16 != 0,
            };
            check!(
                adjusted(Ways::default(), Older::default(), now) == inferred(now),
                "{now:?}"
            );
        }
    }

    #[test]
    fn every_answer_is_offered_once_in_orrerys_order() {
        let answers: Vec<Ways> = every_answer().collect();
        // 4 combinations without home or a place, 12 with, 4 answers each.
        check!(answers.len() == 4 + 12 * 4);
        check!(answers[0] == Ways::default());
        check!(answers[1] == ways(&[Way::AtAPlace], None));
        check!(answers[2] == ways(&[Way::AtAPlace], Some(Outside::Yes)));
        check!(answers.last() == Some(&ways(&Way::ALL, Some(Outside::No))));
        for (i, answer) in answers.iter().enumerate() {
            check!(!answers[i + 1..].contains(answer));
        }
    }

    /// Every field a reconcile may change is a project field by that name,
    /// so that the change is recorded as the saver's.
    #[test]
    fn every_field_said_by_is_a_project_field() {
        use crate::project::field::ProjectFieldType;

        for key in
            SAID_BY
                .into_iter()
                .chain(["regions_description", "take_part_when", "take_part_months"])
        {
            check!(ProjectFieldType::from_name(key).is_some(), "{key}");
        }
        check!(
            ProjectFieldType::from_name(Way::AtAPlace.key())
                == Some(ProjectFieldType::TakePartAtAPlace)
        );
    }

    /// What one way alone says, the older fields say back.
    #[test]
    fn one_way_alone_is_read_back_as_itself() {
        for (chosen, outside) in [
            (Way::Online, None),
            (Way::Outdoors, None),
            (Way::AtHome, None),
            (Way::AtHome, Some(Outside::No)),
            (Way::AtAPlace, Some(Outside::Yes)),
            (Way::AtAPlace, Some(Outside::SomeOfTheTime)),
            (Way::AtAPlace, Some(Outside::No)),
        ] {
            let ways = ways(&[chosen], outside);
            let older = Older {
                at_an_address: ways.at_a_place,
                ..derived(ways)
            };
            check!(inferred(older) == ways, "{chosen:?} {outside:?}");
        }
    }

    #[test]
    fn months_are_saved_as_their_numbers() {
        let months = Months::of([6, 4, 5, 4, 13, 0]);
        check!(months.saved() == "4,5,6");
        check!(Months::from_saved("4, 5,6,x") == months);
        check!(Months::from_saved("").is_empty());
    }

    #[test]
    fn months_in_season_are_said_as_runs() {
        check!(Months::of(4..=12).said() == "April to December");
        check!(Months::of([6]).said() == "June");
        check!(Months::of([1, 2, 11, 12]).said() == "November to February");
        check!(Months::of([3, 4, 9, 10]).said() == "March to April and September to October");
        check!(Months::of(1..=12).said() == "all year");
    }

    #[test]
    fn countries_are_saved_in_their_order() {
        check!(countries_from_saved("ca, MX,,ca") == vec!["CA".to_string(), "MX".to_string()]);
        check!(countries_saved(&["CA".into(), "MX".into()]) == "CA,MX");
        check!(
            joined(&["A".into(), "B".into(), "C".into()]) == "A, B and C"
                && joined(&["A".into(), "B".into()]) == "A and B"
        );
    }

    #[test]
    fn how_people_take_part_reads_as_a_choice() {
        let mut taking_part = TakingPart {
            ways: ways(&[Way::Online, Way::Outdoors], None),
            ..TakingPart::default()
        };
        check!(taking_part.how().as_deref() == Some("Online or outdoors on your own"));
        check!(taking_part.setting() == None);

        taking_part.ways = ways(&Way::ALL, Some(Outside::SomeOfTheTime));
        check!(
            taking_part.how().as_deref()
                == Some("Online, at home, outdoors on your own, or at a specific place or event")
        );
        check!(taking_part.setting() == Some("Indoors and outdoors"));
    }

    #[test]
    fn a_project_that_doesnt_say_how_says_where_it_can_be_done() {
        let taking_part = TakingPart {
            indoors: true,
            outdoors: true,
            ..TakingPart::default()
        };
        check!(taking_part.how().as_deref() == Some("Indoors or outdoors"));
        check!(TakingPart::default().how() == None);
    }

    #[test]
    fn when_people_take_part_is_said_with_its_months() {
        let season = TakingPart {
            when: Some(When::Season),
            months: Months::of([4, 5]),
            ..TakingPart::default()
        };
        check!(season.when().as_deref() == Some("In season, April to May"));
        let anytime = TakingPart {
            when: Some(When::Anytime),
            ..TakingPart::default()
        };
        check!(anytime.when().as_deref() == Some("Anytime"));
        check!(TakingPart::default().when() == None);
    }
}
