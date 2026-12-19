//! Who a project or an event is for, the same for both (orrery's
//! `detail::audience`, Darlene's audience redesign, Dec 2026): open to
//! everyone or for specific audiences (`specific_audience`); which
//! audiences, from a list of them ([`ChoiceList::AudienceGroup`]); the ages
//! it suits, as bands of the Audience list ([`ChoiceList::Audience`]); and
//! more about who it's for, in the organizer's words (`limited_to`). The
//! forms ask it ([`form`]); the pages, the cards and the finders show it: a
//! line on a card ([`Audience::line`]), and a headline with a note on a page
//! ([`Audience::headline`], [`Audience::note`]).
//!
//! The age bands don't overlap: each starts at the age it gives
//! ([`ChoiceValue::age_from`]) and runs to the next one's start, the oldest
//! without end. So "13 and older" is every band starting at 13 or later,
//! which the finders' age filters find as they find any band.
//!
//! An event's ages aren't asked or shown ([`ages_asked`]).

pub mod form;

use std::collections::{BTreeSet, HashMap};

use anyhow::Error;
use serde_json::{Value, json};

use crate::{
    choice::{ChoiceList, ChoiceValue, OrreryValue},
    rewrite::Described,
};

/// Whether `of`'s ages are asked and shown, as orrery's `ages_asked`. An
/// event's aren't (Darlene, Dec 11 2026): its form doesn't ask them, and
/// its page, card, Markdown, structured data and the Event Finder don't show
/// them or search by them. What an event has saved is kept, for when
/// they're asked again, but one made open to everyone saves every band, as
/// that means.
pub const fn ages_asked(of: Described) -> bool {
    match of {
        Described::Event => false,
        Described::Project => true,
    }
}

/// The question the forms' section asks, and the pages' row.
pub const WHO_TITLE: &str = "Who can participate?";

/// The answer that anyone may take part.
pub const EVERYONE_WELCOME: &str = "Open to everyone";

/// The answer that it's meant for specific audiences, which are then chosen
/// ([`GROUPS_LEGEND`]) or described ([`DETAILS_LABEL`]).
pub const SPECIFIC_AUDIENCES: &str = "For a specific audience";

/// The question of which audiences it's for.
pub const GROUPS_LEGEND: &str = "Which audiences?";

/// The help under the audiences.
pub const GROUPS_HELP: &str = "Select all that apply, or describe your audience below.";

/// The help over the age groups, once they're asked one by one.
pub const AGES_HELP: &str = "Select all that apply.";

/// The title of more about who it's for (`limited_to`).
pub const DETAILS_LABEL: &str = "Audience details";

/// The help under more about who one of `of` is for: what it may say,
/// which is too long for the field to show while it's empty on a phone.
/// It's needed for specific audiences, which it describes, and the form
/// says so when it's missing. Where the ages aren't asked ([`ages_asked`]),
/// there's no question below for it to leave age limits to.
pub const fn details_help(of: Described) -> &'static str {
    if ages_asked(of) {
        "Say who can take part. Include any professional roles, membership requirements, or age limits the question below doesn't cover."
    } else {
        "Say who can take part. Include any professional roles, membership requirements, or age limits."
    }
}

/// What the field for more about who it's for shows while it's empty.
pub const DETAILS_HINT: &str = "e.g., Girl Scout members ages 13 and older";

/// The problem with "Other" chosen and not described.
pub const OTHER_MISSING: &str = "Say who the other audience is.";

/// The most characters (code points) more about who it's for may have, as
/// orrery's `LIMITED_TO_LIMIT`.
pub const DETAILS_LIMIT: usize = 140;

/// The question of the ages it suits, asked only for specific audiences.
pub fn ages_legend(of: Described) -> &'static str {
    match of {
        Described::Event => "What ages is this event suitable for?",
        Described::Project => "What ages is this project suitable for?",
    }
}

/// The problem with age groups asked one by one and none chosen.
pub fn ages_missing(of: Described) -> &'static str {
    match of {
        Described::Event => "Choose the ages your event is suitable for.",
        Described::Project => "Choose the ages your project is suitable for.",
    }
}

/// The problem with specific audiences that are neither chosen nor
/// described.
pub fn audience_missing(of: Described) -> &'static str {
    match of {
        Described::Event => "Choose who the event is for, or describe them here.",
        Described::Project => "Choose who the project is for, or describe them here.",
    }
}

/// The problem with specific audiences that aren't described, where they
/// aren't chosen from a list ([`form::OFFER_GROUPS`]).
pub fn audience_undescribed(of: Described) -> &'static str {
    match of {
        Described::Event => "Describe who the event is for.",
        Described::Project => "Describe who the project is for.",
    }
}

/// The minimum ages the forms offer answers of their own for ("Ages 13 and
/// older"), youngest first.
pub const MINIMUM_AGES: [i64; 2] = [13, 18];

/// The kind of audience a value of the audience groups is, which the forms
/// ask it under; orrery's facet for it.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    sqlx::Type,
    serde::Serialize,
    serde::Deserialize,
)]
pub enum AudienceKind {
    Professional,
    SciStarter,
    Partner,
}

impl AudienceKind {
    /// The kinds, in the order the forms ask them.
    pub const ALL: [AudienceKind; 3] = [
        AudienceKind::Professional,
        AudienceKind::SciStarter,
        AudienceKind::Partner,
    ];

    /// The kind `key` names ([`AudienceKind::key`]).
    pub fn from_key(key: &str) -> Option<AudienceKind> {
        AudienceKind::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// How the forms head the audiences of the kind.
    pub fn label(self) -> &'static str {
        match self {
            AudienceKind::Professional => "Professional audiences",
            AudienceKind::SciStarter => "SciStarter communities",
            AudienceKind::Partner => "Partner communities",
        }
    }

    /// The kind as a form submits it, and as orrery's facet names it.
    pub fn key(self) -> &'static str {
        match self {
            AudienceKind::Professional => "professional",
            AudienceKind::SciStarter => "scistarter",
            AudienceKind::Partner => "partner",
        }
    }
}

/// One band of ages, a value of the Audience list ("Ages 13–17").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgeBand {
    pub slug: String,
    pub name: String,

    /// The age it starts at.
    pub from: i64,
}

/// The age bands offered, youngest first, with the retired values that
/// older links and partners may still name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgeBands {
    bands: Vec<AgeBand>,

    /// The retired values here, by slug, each with the age it stood for
    /// every band from ([`OrreryValue::RETIRED_AGES`]).
    retired: Vec<(String, i64)>,
}

impl AgeBands {
    /// The bands among `values`, the Audience list's: those still offered
    /// that say the age they start at.
    pub fn of(values: &[ChoiceValue]) -> AgeBands {
        let mut bands: Vec<AgeBand> = values
            .iter()
            .filter(|value| value.list == ChoiceList::Audience && value.deprecated.is_none())
            .filter_map(|value| {
                Some(AgeBand {
                    slug: value.slug.clone(),
                    name: value.name.clone(),
                    from: value.age_from?,
                })
            })
            .collect();
        bands.sort_by_key(|band| band.from);
        let retired = values
            .iter()
            .filter_map(|value| {
                OrreryValue::RETIRED_AGES
                    .iter()
                    .find(|(retired, _)| retired.is(value))
                    .map(|(_, age)| (value.slug.clone(), *age))
            })
            .collect();
        AgeBands { bands, retired }
    }

    pub async fn load() -> Result<AgeBands, Error> {
        Ok(AgeBands::of(&ChoiceValue::all(ChoiceList::Audience).await?))
    }

    pub fn iter(&self) -> impl Iterator<Item = &AgeBand> {
        self.bands.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.bands.is_empty()
    }

    pub fn get(&self, slug: &str) -> Option<&AgeBand> {
        self.bands.iter().find(|band| band.slug == slug)
    }

    /// The slugs of the bands for `age` and older, youngest first.
    pub fn from(&self, age: i64) -> Vec<String> {
        self.bands
            .iter()
            .filter(|band| band.from >= age)
            .map(|band| band.slug.clone())
            .collect()
    }

    /// The slugs of the bands holding any age from `youngest` to `oldest`
    /// (no limit when None), youngest first: a band runs from its own age
    /// to the next band's.
    pub fn overlapping(&self, youngest: i64, oldest: Option<i64>) -> Vec<String> {
        self.bands
            .iter()
            .enumerate()
            .filter(|(at, band)| {
                let starts_in_time = oldest.is_none_or(|oldest| band.from <= oldest);
                let ends_in_time = self
                    .bands
                    .get(at + 1)
                    .is_none_or(|next| next.from > youngest);
                starts_in_time && ends_in_time
            })
            .map(|(_, band)| band.slug.clone())
            .collect()
    }

    /// Every band's slug, youngest first: all ages.
    pub fn all(&self) -> Vec<String> {
        self.from(i64::MIN)
    }

    /// The bands among `slugs`, youngest first, each once; slugs that aren't
    /// bands (a retired value's) follow, in the order given.
    pub fn arrange<'s>(&self, slugs: impl IntoIterator<Item = &'s String>) -> Vec<String> {
        let slugs: Vec<&String> = slugs.into_iter().collect();
        let mut arranged: Vec<String> = self
            .bands
            .iter()
            .filter(|band| slugs.contains(&&band.slug))
            .map(|band| band.slug.clone())
            .collect();
        for slug in slugs {
            if self.get(slug).is_none() && !arranged.contains(slug) {
                arranged.push(slug.clone());
            }
        }
        arranged
    }

    /// Whether `slug` names a retired value that stood for bands.
    pub fn is_retired(&self, slug: &str) -> bool {
        self.retired.iter().any(|(retired, _)| retired == slug)
    }

    /// `slugs`, as a link or a partner that names a retired value means
    /// them: each retired value is the bands it stood for.
    pub fn as_meant<'s>(&self, slugs: impl IntoIterator<Item = &'s String>) -> Vec<String> {
        let mut meant: Vec<String> = Vec::new();
        for slug in slugs {
            let stood_for = match self.retired.iter().find(|(retired, _)| retired == slug) {
                Some((_, age)) => self.from(*age),
                None => vec![slug.clone()],
            };
            for slug in stood_for {
                if !meant.contains(&slug) {
                    meant.push(slug);
                }
            }
        }
        meant
    }

    /// The ages the bands `slugs` cover, as runs that don't break, youngest
    /// first. Slugs that aren't bands are left out.
    pub fn spans<'s>(&self, slugs: impl IntoIterator<Item = &'s String>) -> Vec<Span> {
        let slugs: Vec<&String> = slugs.into_iter().collect();
        let mut spans: Vec<Span> = Vec::new();
        let mut open: Option<i64> = None;
        for band in &self.bands {
            match (slugs.contains(&&band.slug), open) {
                (true, None) => open = Some(band.from),
                (false, Some(from)) => {
                    spans.push(Span {
                        from,
                        to: Some(band.from - 1),
                    });
                    open = None;
                }
                _ => {}
            }
        }
        if let Some(from) = open {
            spans.push(Span { from, to: None });
        }
        spans
    }

    /// How the forms answer "What ages?" for the bands `slugs`: all of them,
    /// those from one of [`MINIMUM_AGES`], or bands chosen one by one (none
    /// at all among them).
    pub fn reach<'s>(&self, slugs: impl IntoIterator<Item = &'s String>) -> Reach {
        let arranged = self.arrange(slugs);
        if arranged.is_empty() || self.is_empty() {
            return Reach::Chosen;
        }
        if arranged == self.all() {
            return Reach::All;
        }
        MINIMUM_AGES
            .iter()
            .find(|age| arranged == self.from(**age))
            .map_or(Reach::Chosen, |age| Reach::From(*age))
    }

    /// The slugs of the bands `reach` stands for, with `chosen` the bands
    /// chosen one by one, youngest first.
    pub fn of_reach<'s>(
        &self,
        reach: Reach,
        chosen: impl IntoIterator<Item = &'s String>,
    ) -> Vec<String> {
        match reach {
            Reach::All => self.all(),
            Reach::From(age) => self.from(age),
            Reach::Chosen => self.arrange(chosen),
        }
    }

    /// What the bands `slugs` say of the ages, in words ([`Words`]); nothing
    /// when they say every age, or none.
    pub fn words<'s>(
        &self,
        slugs: impl IntoIterator<Item = &'s String>,
        words: Words,
    ) -> Option<String> {
        let spans = self.spans(slugs);
        let youngest = self.bands.first()?.from;
        match spans.as_slice() {
            [] => None,
            [Span { from, to: None }] if *from == youngest => None,
            spans => Some(format!(
                "Ages {}",
                spans
                    .iter()
                    .map(|span| span.words(words))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }
}

/// A run of ages: from one, to another or without end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub from: i64,
    pub to: Option<i64>,
}

impl Span {
    fn words(self, words: Words) -> String {
        match (self.to, words) {
            (Some(to), _) => format!("{}–{to}", self.from),
            (None, Words::Short) => format!("{}+", self.from),
            (None, Words::Long) => format!("{} and older", self.from),
        }
    }
}

/// How much room the words have: a card's ("Ages 13+"), or a page's ("Ages
/// 13 and older").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    Short,
    Long,
}

/// The answer to "What ages?", as the forms ask it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    #[default]
    All,

    /// One of [`MINIMUM_AGES`] and older.
    From(i64),

    /// The bands chosen one by one.
    Chosen,
}

impl Reach {
    /// The answers, in the order the forms offer them.
    pub fn offered() -> Vec<Reach> {
        std::iter::once(Reach::All)
            .chain(MINIMUM_AGES.iter().map(|age| Reach::From(*age)))
            .chain(std::iter::once(Reach::Chosen))
            .collect()
    }

    /// The answer's value in the form.
    pub fn key(self) -> String {
        match self {
            Reach::All => "all".into(),
            Reach::From(age) => age.to_string(),
            Reach::Chosen => "chosen".into(),
        }
    }

    /// The answer a form's value is, if it's one offered.
    pub fn from_key(key: &str) -> Option<Reach> {
        Reach::offered()
            .into_iter()
            .find(|reach| reach.key() == key.trim())
    }

    pub fn label(self) -> String {
        match self {
            Reach::All => "All ages".into(),
            Reach::From(age) => format!("Ages {age} and older"),
            Reach::Chosen => "Select age groups".into(),
        }
    }
}

/// The audience groups, in the order the forms offer them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudienceGroups(Vec<ChoiceValue>);

impl AudienceGroups {
    pub fn new(groups: Vec<ChoiceValue>) -> AudienceGroups {
        AudienceGroups(groups)
    }

    pub async fn load() -> Result<AudienceGroups, Error> {
        Ok(AudienceGroups(
            ChoiceValue::all(ChoiceList::AudienceGroup).await?,
        ))
    }

    pub fn get(&self, slug: &str) -> Option<&ChoiceValue> {
        self.0.iter().find(|group| group.slug == slug)
    }

    /// The groups the forms offer under `kind`: those still offered, and of
    /// those no longer offered, the ones among `kept`.
    pub fn offered(&self, kind: AudienceKind, kept: &BTreeSet<String>) -> Vec<&ChoiceValue> {
        self.0
            .iter()
            .filter(|group| group.audience_kind == Some(kind) && group.offered_to(kept))
            .collect()
    }

    /// The groups `slugs` name, in the list's order.
    pub fn among<'s>(&self, slugs: impl IntoIterator<Item = &'s String>) -> Vec<ChoiceValue> {
        let slugs: Vec<&String> = slugs.into_iter().collect();
        self.0
            .iter()
            .filter(|group| slugs.contains(&&group.slug))
            .cloned()
            .collect()
    }

    /// Whether `slugs` include "Other".
    pub fn other_among<'s>(&self, slugs: impl IntoIterator<Item = &'s String>) -> bool {
        slugs
            .into_iter()
            .any(|slug| self.get(slug).is_some_and(|group| group.other))
    }
}

/// Who a project or an event is for, as saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Audience {
    /// Whether it's for specific audiences, rather than open to everyone.
    pub specific: bool,

    /// The audiences it's for, in the list's order.
    pub groups: Vec<ChoiceValue>,

    /// The ages it suits, as the slugs of age bands.
    pub ages: Vec<String>,

    /// More about who it's for (`limited_to`), trimmed.
    pub details: String,
}

impl Audience {
    /// Who it is for as one of `of` shows it: without its ages, if they
    /// aren't shown ([`ages_asked`]).
    pub fn shown(mut self, of: Described) -> Audience {
        if !ages_asked(of) {
            self.ages.clear();
        }
        self
    }

    /// Who `target`, a project or an event, saying `specific` and `details`
    /// of itself, is for: with the audiences and ages it picks.
    pub async fn read(target: &str, specific: bool, details: &str) -> Result<Audience, Error> {
        Ok(Audience {
            specific,
            groups: ChoiceValue::picked_by(ChoiceList::AudienceGroup, target).await?,
            ages: ChoiceValue::picked_by(ChoiceList::Audience, target)
                .await?
                .into_iter()
                .map(|value| value.slug)
                .collect(),
            details: details.trim().to_string(),
        })
    }

    /// Who each of `targets` is for, by target, each given as its id with
    /// what it says of itself: whether it's for specific audiences, and
    /// more about who.
    pub async fn read_each(
        targets: Vec<(String, bool, String)>,
    ) -> Result<HashMap<String, Audience>, Error> {
        let ids: Vec<String> = targets.iter().map(|(id, _, _)| id.clone()).collect();
        let mut groups = ChoiceValue::picked_by_each(ChoiceList::AudienceGroup, &ids).await?;
        let mut ages = ChoiceValue::picked_by_each(ChoiceList::Audience, &ids).await?;
        Ok(targets
            .into_iter()
            .map(|(id, specific, details)| {
                let audience = Audience {
                    specific,
                    groups: groups.remove(&id).unwrap_or_default(),
                    ages: ages
                        .remove(&id)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|value| value.slug)
                        .collect(),
                    details: details.trim().to_string(),
                };
                (id, audience)
            })
            .collect())
    }

    /// The audiences named, "Other" left out: what `details` says stands for
    /// it.
    fn named(&self) -> Vec<&str> {
        self.groups
            .iter()
            .filter(|group| !group.other)
            .map(|group| group.name.as_str())
            .collect()
    }

    /// Who it's for, on a card: the audiences, a few of them and how many
    /// more, then the ages; for one open to everyone, the ages, if they say
    /// anything. Neither the ages nor a group's being limited are ever summed
    /// up as "+2": only audiences past the second are.
    pub fn line(&self, bands: &AgeBands) -> String {
        let ages = bands.words(&self.ages, Words::Short);
        if !self.specific {
            return ages.unwrap_or_else(|| EVERYONE_WELCOME.into());
        }
        let named = self.named();
        let who = match named.len() {
            0 => self.said(),
            1 | 2 => named.join(", "),
            more => format!("{}, {} +{}", named[0], named[1], more - 2),
        };
        match ages {
            Some(ages) => format!("{who} · {ages}"),
            None => who,
        }
    }

    /// Who it's for, on a page: every audience, then the ages; for one open
    /// to everyone, the ages, if they say anything. More about it follows
    /// ([`Audience::note`]).
    pub fn headline(&self, bands: &AgeBands) -> String {
        let ages = bands.words(&self.ages, Words::Long);
        if !self.specific {
            return ages.unwrap_or_else(|| EVERYONE_WELCOME.into());
        }
        let named = self.named();
        let who = if named.is_empty() {
            self.said()
        } else {
            in_a_list(&named)
        };
        match ages {
            Some(ages) => format!("{who} · {ages}"),
            None => who,
        }
    }

    /// More about who it's for, under the headline: what the organizer said,
    /// unless the headline already says it.
    pub fn note(&self) -> Option<&str> {
        let in_headline = self.specific && self.named().is_empty();
        (!self.details.is_empty() && !in_headline).then_some(self.details.as_str())
    }

    /// For one for specific audiences that names none from the list: what
    /// the organizer said of them.
    fn said(&self) -> String {
        if self.details.is_empty() {
            "For a specific audience".into()
        } else {
            self.details.clone()
        }
    }

    /// Who it's for, as schema.org `Audience`s: each audience it names, or
    /// what the organizer said of them, then each run of ages it suits as a
    /// `PeopleAudience`; no ages for one for all ages.
    pub fn schema_org(&self, bands: &AgeBands) -> Vec<Value> {
        let named = self.named();
        let groups: Vec<String> = if !self.specific {
            Vec::new()
        } else if named.is_empty() {
            (!self.details.is_empty())
                .then(|| self.details.clone())
                .into_iter()
                .collect()
        } else {
            named.into_iter().map(str::to_owned).collect()
        };
        let ages = match bands.words(&self.ages, Words::Short) {
            Some(_) => bands.spans(&self.ages),
            None => Vec::new(),
        };
        groups
            .into_iter()
            .map(|group| json!({"@type": "Audience", "audienceType": group}))
            .chain(ages.into_iter().map(|span| {
                let mut audience = json!({"@type": "PeopleAudience", "suggestedMinAge": span.from});
                if let Some(to) = span.to {
                    audience["suggestedMaxAge"] = json!(to);
                }
                audience
            }))
            .collect()
    }
}

/// Who a project or an event is for, as it's saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedAudience {
    pub specific: bool,

    /// The slugs of the audiences chosen.
    pub groups: BTreeSet<String>,

    /// The slugs of the age bands it suits.
    pub ages: BTreeSet<String>,

    /// More about who it's for, trimmed.
    pub details: String,
}

/// Whether something orrery sends is for specific audiences: as it says, or,
/// from an orrery that predates the question, as its `limited_to` said it
/// before there was one, by naming anyone.
pub fn synced_specific(specific: Option<bool>, limited_to: &str) -> bool {
    specific.unwrap_or_else(|| !limited_to.trim().is_empty())
}

/// Which of the fields of who something is for a sender of the API sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SentAudience {
    pub specific: bool,
    pub groups: bool,
    pub details: bool,
}

impl SavedAudience {
    /// Settle who something is for, as the API saved what was `sent` of it
    /// over what it was saved with, the same for projects and events, as
    /// orrery's API settles it. A sender that doesn't say whether it's for
    /// specific audiences but names some, by the list or, as senders did
    /// before there was a choice, in its own words (`limited_to`), says
    /// that it is. Audiences are kept only by something for specific
    /// audiences. Something `new` and open to everyone, sent with no ages,
    /// is for every age, of `bands`.
    pub fn settle_sent(&mut self, sent: SentAudience, new: bool, bands: &AgeBands) {
        self.details = self.details.trim().to_string();
        let names_some =
            (sent.groups && !self.groups.is_empty()) || (sent.details && !self.details.is_empty());
        if !sent.specific && names_some {
            self.specific = true;
        }
        if !self.specific {
            self.groups.clear();
        }
        if new && !self.specific && self.ages.is_empty() {
            self.ages = bands.all().into_iter().collect();
        }
    }
}

/// Who something is for, with the age bands that put its ages in words: as
/// its page, its card and its Markdown show it, which is without its ages
/// if they aren't shown ([`ages_asked`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    pub audience: Audience,
    pub bands: AgeBands,
}

impl Who {
    /// Who one of `of` is for, saved as `audience`, as it's shown.
    pub fn shown(of: Described, audience: Audience, bands: AgeBands) -> Who {
        Who {
            audience: audience.shown(of),
            bands,
        }
    }

    /// Who `target`, one of `of`, saying `specific` and `details` of itself,
    /// is for ([`Audience::read`]), as it's shown.
    pub async fn read(
        of: Described,
        target: &str,
        specific: bool,
        details: &str,
    ) -> Result<Who, Error> {
        Ok(Who::shown(
            of,
            Audience::read(target, specific, details).await?,
            AgeBands::load().await?,
        ))
    }

    /// On a card ([`Audience::line`]).
    pub fn line(&self) -> String {
        self.audience.line(&self.bands)
    }

    /// On a page ([`Audience::headline`]).
    pub fn headline(&self) -> String {
        self.audience.headline(&self.bands)
    }

    /// More about it, under the headline ([`Audience::note`]).
    pub fn note(&self) -> Option<&str> {
        self.audience.note()
    }

    /// As schema.org `Audience`s ([`Audience::schema_org`]).
    pub fn schema_org(&self) -> Vec<Value> {
        self.audience.schema_org(&self.bands)
    }
}

/// Names in a sentence: "A", "A and B", "A, B and C".
fn in_a_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use assert2::check;

    /// A value of `list` as orrery's lists have it after core 0316 and 0317.
    fn value(list: ChoiceList, slug: &str, name: &str, id: i64, position: i64) -> ChoiceValue {
        ChoiceValue {
            position,
            ..ChoiceValue::sample(list, slug, name, Some(id))
        }
    }

    /// The Audience list after core 0316, the 35–64 band given id 496, with
    /// the retired values.
    pub fn audience_values() -> Vec<ChoiceValue> {
        let band = |slug: &str, name: &str, id: i64, from: i64, position: i64| ChoiceValue {
            age_from: Some(from),
            ..value(ChoiceList::Audience, slug, name, id, position)
        };
        let retired = |slug: &str, name: &str, id: i64, position: i64| ChoiceValue {
            deprecated: Some(common::timestring::TimeString::now()),
            ..value(ChoiceList::Audience, slug, name, id, position)
        };
        vec![
            band("ages-6-9", "Ages 6–9", 111, 6, 0),
            band("ages-10-12", "Ages 10–12", 112, 10, 1),
            band("ages-13-17", "Ages 13–17", 113, 13, 2),
            band("ages-18-24", "Ages 18–24", 114, 18, 3),
            band("ages-25-34", "Ages 25–34", 115, 25, 4),
            band("ages-35-64", "Ages 35–64", 496, 35, 5),
            band("ages-65", "Ages 65+", 118, 65, 6),
            retired("adults", "Adults", 116, 7),
            retired("families", "Families", 117, 8),
        ]
    }

    pub fn bands() -> AgeBands {
        AgeBands::of(&audience_values())
    }

    pub fn group(slug: &str, name: &str, kind: AudienceKind) -> ChoiceValue {
        ChoiceValue {
            audience_kind: Some(kind),
            other: name == "Other",
            ..ChoiceValue::sample(ChoiceList::AudienceGroup, slug, name, None)
        }
    }

    pub fn groups() -> AudienceGroups {
        AudienceGroups::new(group_values())
    }

    /// The audience groups after core 0317.
    pub fn group_values() -> Vec<ChoiceValue> {
        vec![
            group(
                "k-12-educators",
                "K–12 educators",
                AudienceKind::Professional,
            ),
            group(
                "librarians",
                "Librarians and library staff",
                AudienceKind::Professional,
            ),
            group(
                "ambassadors",
                "SciStarter Ambassadors",
                AudienceKind::SciStarter,
            ),
            group(
                "champions",
                "SciStarter Champions",
                AudienceKind::SciStarter,
            ),
            group("girl-scouts", "Girl Scouts", AudienceKind::Partner),
            group("osher", "Lifelong learners / Osher", AudienceKind::Partner),
            group("other", "Other", AudienceKind::Partner),
        ]
    }

    /// An orrery that predates the question says it by naming anyone in
    /// `limited_to`; one that asks it says it outright.
    /// A band runs from its own age to the next one's, so the ages from 6
    /// to 12 are two bands, and 18 on is every band from 18.
    #[test]
    fn the_bands_overlapping_ages_hold_any_of_them() {
        let bands = bands();
        check!(bands.overlapping(6, Some(12)) == ["ages-6-9", "ages-10-12"]);
        check!(bands.overlapping(11, Some(13)) == ["ages-10-12", "ages-13-17"]);
        check!(
            bands.overlapping(18, None) == ["ages-18-24", "ages-25-34", "ages-35-64", "ages-65"]
        );
        check!(bands.overlapping(70, None) == ["ages-65"]);
        // Younger than any band is none of them.
        check!(bands.overlapping(0, Some(3)).is_empty());
    }

    #[test]
    fn whether_its_for_specific_audiences_is_synced_from_either_orrery() {
        check!(synced_specific(None, " Girl Scouts "));
        check!(!synced_specific(None, " \t"));
        check!(!synced_specific(
            Some(false),
            "Members only, others welcome"
        ));
        check!(synced_specific(Some(true), ""));
    }

    #[test]
    fn what_the_api_sends_of_who_its_for_is_settled() {
        let bands = bands();
        let settled = |saved: SavedAudience, sent: SentAudience, new: bool| {
            let mut saved = saved;
            saved.settle_sent(sent, new, &bands);
            saved
        };
        let set = |slugs: &[&str]| slugs.iter().map(|slug| slug.to_string()).collect();

        // A sender naming audiences without saying it's for them says it is.
        let named = SavedAudience {
            details: " Girl Scouts ".into(),
            ..SavedAudience::default()
        };
        let sent = SentAudience {
            details: true,
            ..SentAudience::default()
        };
        let audience = settled(named.clone(), sent, false);
        check!(audience.specific);
        check!(audience.details == "Girl Scouts");
        check!(audience.ages.is_empty());

        // Saying outright that it's open to everyone keeps it so, and new,
        // with no ages, it's for every age, its audiences dropped.
        let open = SavedAudience {
            groups: set(&["girl-scouts"]),
            ..named
        };
        let sent = SentAudience {
            specific: true,
            groups: true,
            details: true,
        };
        let audience = settled(open, sent, true);
        check!(!audience.specific);
        check!(audience.groups.is_empty());
        check!(audience.ages.len() == 7);

        // Audiences named by the list say so too.
        let grouped = SavedAudience {
            groups: set(&["osher"]),
            ages: set(&["ages-65"]),
            ..SavedAudience::default()
        };
        let sent = SentAudience {
            groups: true,
            ..SentAudience::default()
        };
        let audience = settled(grouped, sent, true);
        check!(audience.specific);
        check!(audience.ages == set(&["ages-65"]));
    }

    pub fn slugs(slugs: &[&str]) -> Vec<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    fn for_groups(picked: &[&str], ages: Vec<String>, details: &str) -> Audience {
        Audience {
            specific: true,
            groups: groups().among(&slugs(picked)),
            ages,
            details: details.into(),
        }
    }

    #[test]
    fn the_minimum_ages_are_the_bands_from_them() {
        let bands = bands();
        check!(
            bands.from(13)
                == slugs(&[
                    "ages-13-17",
                    "ages-18-24",
                    "ages-25-34",
                    "ages-35-64",
                    "ages-65"
                ])
        );
        check!(
            bands.reach(&slugs(&[
                "ages-65",
                "ages-18-24",
                "ages-25-34",
                "ages-35-64"
            ])) == Reach::From(18)
        );
        check!(bands.reach(&bands.all()) == Reach::All);
        check!(bands.reach(&slugs(&["ages-6-9", "ages-10-12"])) == Reach::Chosen);
        check!(bands.reach(&[]) == Reach::Chosen);
    }

    #[test]
    fn retired_ages_in_a_link_are_the_bands_they_stood_for() {
        let bands = bands();
        check!(bands.as_meant(&slugs(&["adults"])) == bands.from(18));
        check!(bands.as_meant(&slugs(&["ages-6-9", "families"])) == bands.all());
        check!(bands.as_meant(&slugs(&["ages-13-17"])) == slugs(&["ages-13-17"]));
        check!(bands.is_retired("adults"));
        check!(!bands.is_retired("ages-65"));
        // A retired value is no band.
        check!(bands.get("adults").is_none());
    }

    #[test]
    fn bands_that_meet_are_one_span() {
        let bands = bands();
        check!(
            bands.spans(&slugs(&["ages-6-9", "ages-10-12", "ages-13-17"]))
                == vec![Span {
                    from: 6,
                    to: Some(17)
                }]
        );
        check!(
            bands.words(&slugs(&["ages-6-9", "ages-13-17", "ages-65"]), Words::Short)
                == Some("Ages 6–9, 13–17, 65+".into())
        );
        check!(bands.words(&bands.from(18), Words::Long) == Some("Ages 18 and older".into()));
        check!(bands.words(&bands.all(), Words::Short) == None);
        check!(bands.words(&[], Words::Short) == None);
    }

    #[test]
    fn answers_round_trip_through_their_keys() {
        for reach in Reach::offered() {
            check!(Reach::from_key(&reach.key()) == Some(reach));
        }
        check!(Reach::from_key("21") == None);
    }

    #[test]
    fn darlenes_examples_read_as_she_has_them() {
        let bands = bands();
        let everyone = Audience {
            ages: bands.all(),
            ..Audience::default()
        };
        check!(everyone.line(&bands) == "Open to everyone");
        check!(everyone.headline(&bands) == "Open to everyone");

        let adults = Audience {
            ages: bands.from(18),
            ..Audience::default()
        };
        check!(adults.line(&bands) == "Ages 18+");
        check!(adults.headline(&bands) == "Ages 18 and older");

        let librarians = for_groups(
            &["librarians"],
            bands.all(),
            "Others interested in library programming are welcome.",
        );
        check!(librarians.line(&bands) == "Librarians and library staff");
        check!(librarians.note() == Some("Others interested in library programming are welcome."));

        let scouts = for_groups(&["girl-scouts"], bands.from(13), "Current members only.");
        check!(scouts.line(&bands) == "Girl Scouts · Ages 13+");
        check!(scouts.headline(&bands) == "Girl Scouts · Ages 13 and older");

        let both = for_groups(&["ambassadors", "champions"], bands.all(), "");
        check!(both.headline(&bands) == "SciStarter Ambassadors and SciStarter Champions");
        check!(both.note() == None);
    }

    #[test]
    fn other_is_what_the_organizer_said() {
        let bands = bands();
        let osher = for_groups(&["other"], bands.all(), "Osher members only");
        check!(osher.line(&bands) == "Osher members only");
        check!(osher.headline(&bands) == "Osher members only");
        check!(osher.note() == None);

        let text_only = for_groups(&[], bands.from(18), "Library cardholders");
        check!(text_only.line(&bands) == "Library cardholders · Ages 18+");

        let unsaid = for_groups(&[], bands.all(), "");
        check!(unsaid.line(&bands) == "For a specific audience");
    }

    #[test]
    fn a_card_sums_up_audiences_past_the_second_but_never_the_ages() {
        let bands = bands();
        let many = for_groups(
            &["k-12-educators", "librarians", "ambassadors", "girl-scouts"],
            bands.from(18),
            "",
        );
        check!(many.line(&bands) == "K–12 educators, Librarians and library staff +2 · Ages 18+");
        check!(
            many.headline(&bands)
                == "K–12 educators, Librarians and library staff, SciStarter Ambassadors and Girl Scouts · Ages 18 and older"
        );
    }

    #[test]
    fn details_of_one_open_to_everyone_are_a_note() {
        let bands = bands();
        let open = Audience {
            ages: slugs(&["ages-6-9", "ages-10-12"]),
            details: "Children must come with an adult".into(),
            ..Audience::default()
        };
        check!(open.line(&bands) == "Ages 6–12");
        check!(open.note() == Some("Children must come with an adult"));
        check!(
            open.schema_org(&bands)
                == vec![
                    json!({"@type": "PeopleAudience", "suggestedMinAge": 6, "suggestedMaxAge": 12})
                ]
        );
    }

    #[test]
    fn schema_org_names_the_audiences_and_each_run_of_ages() {
        let bands = bands();
        let educators = Audience {
            specific: true,
            groups: groups().among(&slugs(&["k-12-educators", "other"])),
            ages: slugs(&["ages-6-9", "ages-65"]),
            details: "Bring your class".into(),
        };
        check!(
            educators.schema_org(&bands)
                == vec![
                    json!({"@type": "Audience", "audienceType": "K–12 educators"}),
                    json!({"@type": "PeopleAudience", "suggestedMinAge": 6, "suggestedMaxAge": 9}),
                    json!({"@type": "PeopleAudience", "suggestedMinAge": 65}),
                ]
        );
        let everyone = Audience {
            ages: bands.all(),
            ..Audience::default()
        };
        check!(everyone.schema_org(&bands).is_empty());
    }
}
