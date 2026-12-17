//! The project form's values: what it shows, and what a submission says.
//!
//! Most of a project is plain text, yes-or-no flags, and picks from lists.
//! Each kind is named by an enum ([`Text`], [`Flag`], [`List`]) whose values
//! are the fields themselves, by the keys the schema page lists them under
//! ([`crate::schema::fields::PROJECT`]), so reading a submission, filling the
//! form from a saved project, comparing an edit with what was saved, and
//! saving all work from the one list of them. The answers from fixed sets
//! (difficulty, where, status, promotion) are the schema's own [`Fixed`]
//! answers.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

pub use crate::add::related::Related;
use crate::{
    add::related::RelatedSubmission,
    api::fields::{Fixed, Listing, posted_answer},
    audience::{AgeBands, form::AudienceAnswers},
    choice::OrreryValue,
    choice::order::Order,
    contact::FlatContacts,
    project::where_and_how::{Months, Outside, Way, Ways, When, countries_from_saved},
    project::{ProjectStatus, all::ProjectAll, record, reference::ReferenceType},
    rewrite::Described,
    schema::fields::{
        DONE_IN_A_RANGE, PROJECT, PROJECT_DIFFICULTIES, PROJECT_LOCATION_TYPES,
        PROJECT_PROMOTION_TIMES, PROJECT_STATUSES,
    },
    social_accounts::Accounts,
};

/// How a text field is entered and checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// One line.
    Line,
    /// Paragraphs.
    Long,
    /// A whole web address.
    Url,
    /// An email address.
    Email,
}

macro_rules! texts {
    ($($variant:ident = $name:literal : $kind:ident,)*) => {
        /// A field holding text.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Text {
            $($variant,)*
        }

        impl Text {
            pub const ALL: &'static [Text] = &[$(Text::$variant,)*];

            /// The key it's submitted and saved under.
            pub fn name(self) -> &'static str {
                match self {
                    $(Text::$variant => $name,)*
                }
            }

            pub fn kind(self) -> TextKind {
                match self {
                    $(Text::$variant => TextKind::$kind,)*
                }
            }

            pub fn named(name: &str) -> Option<Text> {
                match name {
                    $($name => Some(Text::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

texts! {
    ContactName = "contact_name": Line,
    ContactAffiliation = "contact_affiliation": Line,
    ContactEmail = "contact_email": Email,
    ContactPhone = "contact_phone": Line,
    ContactAddress = "contact_address": Line,
    NotificationEmail = "notification_email": Email,
    ManagerName = "additional_contact_name": Line,
    ManagerAffiliation = "additional_contact_affiliation": Line,
    ManagerEmail = "additional_contact_email": Email,
    ManagerPhone = "additional_contact_phone": Line,
    ManagerAddress = "additional_contact_address": Line,
    Presenter = "presenter": Line,
    Goal = "goal": Line,
    Task = "task": Line,
    Description = "description": Long,
    ImageCredit = "image_credit": Line,
    Url = "url": Url,
    TwitterName = "twitter_name": Line,
    FacebookPage = "facebook_page": Line,
    InstagramPage = "instagram_page": Line,
    LinkedinPage = "linkedin_page": Line,
    BlogUrl = "blog_url": Url,
    VideoUrl = "video_url": Url,
    VideoLabel = "video_label": Line,
    PracticesHow = "practices_how": Long,
    ParticipationSchedule = "participation_schedule": Line,
    ConsentStatement = "consent_statement": Long,
    HowToJoin = "how_to_join": Long,
    SignupUrl = "signup_url": Url,
    TrainingMaterials = "training_materials": Url,
    ClassroomMaterials = "classroom_materials": Url,
    Materials = "materials": Long,
    AndroidApp = "mobile_app_url_android": Url,
    IosApp = "mobile_app_url_ios": Url,
    SpecialSkills = "special_skills": Long,
    RegionsDescription = "regions_description": Line,
    LocationDescription = "location_description": Line,
    LocationLanduse = "location_landuse": Line,
    LocationName = "location_name": Line,
    Address = "address": Line,
    City = "city": Line,
    State = "state": Line,
    Zip = "zip": Line,
    Country = "country": Line,
    Other = "other": Line,
    DataResults = "data_results": Long,
    DataLicense = "data_license": Long,
    DataUrl = "data_publication_url": Url,
    MetadataUrl = "metadata_publication_url": Url,
    OutcomeOther = "outcome_other": Line,
    UniversityAffiliation = "university_affiliation": Line,
}

impl Text {
    /// What `project`, with the contacts `contacts`, holds of it, as the
    /// form shows it: rich text as the Markdown it says.
    fn of_saved(self, project: &ProjectAll, contacts: &FlatContacts) -> String {
        let text = match self {
            Text::ContactName => &contacts.contact.name,
            Text::ContactAffiliation => &contacts.contact.affiliation,
            Text::ContactEmail => &contacts.contact.email,
            Text::ContactPhone => &contacts.contact.phone,
            Text::ContactAddress => &contacts.contact.address,
            Text::NotificationEmail => &contacts.notification_email,
            Text::ManagerName => &contacts.additional.name,
            Text::ManagerAffiliation => &contacts.additional.affiliation,
            Text::ManagerEmail => &contacts.additional.email,
            Text::ManagerPhone => &contacts.additional.phone,
            Text::ManagerAddress => &contacts.additional.address,
            Text::Presenter => &project.presenter,
            Text::Goal => &project.goal,
            Text::Task => &project.task,
            Text::Description => &project.description,
            Text::ImageCredit => &project.image_credit,
            Text::Url => &project.url,
            Text::TwitterName => &project.twitter_name,
            Text::FacebookPage => &project.facebook_page,
            Text::InstagramPage => &project.instagram_page,
            Text::LinkedinPage => &project.linkedin_page,
            Text::BlogUrl => &project.blog_url,
            Text::VideoUrl => &project.video_url,
            Text::VideoLabel => &project.video_label,
            Text::PracticesHow => &project.practices_how,
            Text::ParticipationSchedule => &project.participation_schedule,
            Text::ConsentStatement => &project.consent_statement,
            Text::HowToJoin => &project.how_to_join,
            Text::SignupUrl => &project.signup_url,
            Text::TrainingMaterials => &project.training_materials,
            Text::ClassroomMaterials => &project.classroom_materials,
            Text::Materials => &project.materials,
            Text::AndroidApp => &project.mobile_app_url_android,
            Text::IosApp => &project.mobile_app_url_ios,
            Text::SpecialSkills => &project.special_skills,
            Text::RegionsDescription => &project.regions_description,
            Text::LocationDescription => &project.location_description,
            Text::LocationLanduse => &project.location_landuse,
            Text::LocationName => &project.location_name,
            Text::Address => &project.address,
            Text::City => &project.city,
            Text::State => &project.state,
            Text::Zip => &project.zip,
            Text::Country => &project.country,
            Text::Other => &project.other,
            Text::DataResults => &project.data_results,
            Text::DataLicense => &project.data_license,
            Text::DataUrl => &project.data_publication_url,
            Text::MetadataUrl => &project.metadata_publication_url,
            Text::OutcomeOther => &project.outcome_other,
            Text::UniversityAffiliation => &project.university_affiliation,
        };
        match self.kind() {
            TextKind::Long => crate::rich_text::editable(text),
            TextKind::Line | TextKind::Url | TextKind::Email => text.clone(),
        }
    }
}

macro_rules! named {
    ($(#[$meta:meta])* $enum:ident { $($variant:ident = $name:literal,)* }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $enum {
            $($variant,)*
        }

        impl $enum {
            pub const ALL: &'static [$enum] = &[$($enum::$variant,)*];

            /// The key it's submitted and saved under.
            pub fn name(self) -> &'static str {
                match self {
                    $($enum::$variant => $name,)*
                }
            }

            pub fn named(name: &str) -> Option<$enum> {
                match name {
                    $($name => Some($enum::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

named! {
    /// A yes-or-no field, a checkbox submitted only when it's ticked.
    /// Whether a project is virtual, and can be done indoors or outdoors,
    /// aren't among them: they follow from how people take part ([`Way`]),
    /// and the save works them out ([`crate::project::where_and_how`]).
    Flag {
        OnDemand = "on_demand",
        InPerson = "in_person",
        DataVisualization = "data_visualization",
    }
}

/// The form's answer to where a project is done for one open in certain
/// countries: saved as across an area (NEAR), with the countries.
pub const IN_CERTAIN_COUNTRIES: &str = "COUNTRIES";

/// Ways of taking part the form asked about once, and no longer does, as
/// they said nothing the others don't (Daniel, 2026-12-04): "On demand"
/// and "In person". A project that said either keeps it through an edit,
/// as a hidden input, and its page doesn't show it.
pub const RETIRED_WAYS: [Flag; 2] = [Flag::OnDemand, Flag::InPerson];

impl Flag {
    fn of_saved(self, project: &ProjectAll) -> bool {
        match self {
            Flag::OnDemand => project.on_demand,
            Flag::InPerson => project.in_person,
            Flag::DataVisualization => project.data_visualization,
        }
    }
}

named! {
    /// A field picking any number of values from a list, as checkboxes
    /// submitted as `<name>[]`.
    List {
        Topics = "topics",
        Activities = "activities",
        Practices = "practices",
        ParticipationTasks = "participation_tasks",
        DataAggregation = "data_aggregation",
        DataAccess = "data_access",
        DataConsent = "data_consent",
        IntendedOutcomes = "intended_outcomes",
        Sponsors = "sponsors",
        Stakeholders = "stakeholders",
    }
}

impl List {
    /// The list it picks from, as the schema page says.
    pub fn listing(self) -> Listing {
        PROJECT
            .field(self.name())
            .and_then(|field| field.kind.listing())
            .unwrap_or_else(|| panic!("{} is a listed project field", self.name()))
    }

    /// The order the form offers its values in: a list staff keep in its
    /// own list order ([`ChoiceList::order`](crate::choice::ChoiceList::order)),
    /// and a fixed list as orrery's project form offers it, by name, but for
    /// the data's consent and aggregation, whose order means something.
    pub fn order(self) -> Order {
        match self.listing() {
            Listing::Choice(list) => list.order(),
            _ => match self {
                List::DataConsent | List::DataAggregation => Order::Stored,
                _ => Order::ByName,
            },
        }
    }

    /// The ids (orrery's) of its values the form never offers (orrery's
    /// `never_offered`): those of the fixed list's that record what a
    /// participant did, which affiliate projects send, rather than describe
    /// the project (Daniel, Dec 2026), "Joined the project" and
    /// "Participated"; and the activity "At home", which "How do people
    /// take part?" asks, and the save keeps in step with it. One saved with
    /// them keeps them, as it keeps any value it doesn't offer.
    pub fn recorded_not_asked(self) -> &'static [i64] {
        const AT_HOME: [i64; 1] = [OrreryValue::AT_HOME.id];
        match self {
            List::ParticipationTasks => &[194, 202],
            List::Activities => &AT_HOME,
            _ => &[],
        }
    }

    /// What `project` picks from it, as the form submits picks: a list
    /// staff keep by its values' slugs, and a fixed list by its values'
    /// names.
    fn of_saved(self, project: &ProjectAll) -> Vec<String> {
        let slugs = |set: &BTreeSet<String>| set.iter().cloned().collect();
        let names = |names: &[String]| names.to_vec();
        match self {
            List::Topics => slugs(&project.topics),
            List::Activities => slugs(&project.activities),
            List::Practices => names(&project.practices),
            List::ParticipationTasks => names(&project.participation_tasks),
            List::DataAggregation => names(&project.data_aggregation),
            List::DataAccess => names(&project.data_access),
            List::DataConsent => names(&project.data_consent),
            List::IntendedOutcomes => names(&project.intended_outcomes),
            List::Sponsors => names(&project.sponsors),
            List::Stakeholders => names(&project.stakeholders),
        }
    }
}

/// A publication about the project.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reference {
    /// The row's key in the form, which its fields are named by.
    pub key: u32,
    pub kind: Option<ReferenceType>,
    pub label: String,
    pub url: String,
    pub citation: String,
    pub detailed_citation: String,
}

impl Reference {
    /// Whether nothing is entered in it, as in a row added and left.
    pub fn is_blank(&self) -> bool {
        [
            &self.label,
            &self.url,
            &self.citation,
            &self.detailed_citation,
        ]
        .iter()
        .all(|text| text.trim().is_empty())
    }
}

/// A principal investigator.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Investigator {
    pub key: u32,
    pub name: String,
    pub affiliation: String,
}

impl Investigator {
    pub fn is_blank(&self) -> bool {
        self.name.trim().is_empty() && self.affiliation.trim().is_empty()
    }
}

/// A file or link offered with the project, such as a data sheet
/// (`participant_files`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resource {
    pub key: u32,
    pub name: String,
    pub url: String,
}

impl Resource {
    pub fn is_blank(&self) -> bool {
        self.name.trim().is_empty() && self.url.trim().is_empty()
    }
}

/// The form's values.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FormValues {
    /// The `?exchange=` a new project's form was opened with, carried in a
    /// hidden field.
    pub exchange: String,

    pub name: String,
    pub texts: BTreeMap<Text, String>,
    pub flags: BTreeSet<Flag>,
    pub lists: BTreeMap<List, Vec<String>>,

    /// Who it's for ([`crate::audience::form`]).
    pub audience: AudienceAnswers,

    /// Whether the contact person is the project manager; `None` until it's
    /// answered.
    pub contact_is_manager: Option<bool>,

    /// The email addresses of the accounts that manage the page, as typed.
    pub managers: String,

    /// The image's address: uploaded, or a link.
    pub image: String,

    /// The tags, separated by commas, as the tag field submits them.
    pub tags: String,

    pub difficulty: Option<Fixed>,
    pub status: Option<Fixed>,

    /// "Time per participation", by orrery's id for the value; blank for
    /// none.
    pub time_per_participation: String,

    /// Where it's done: across an area for one in certain countries, which
    /// `in_countries` tells apart.
    pub location_type: Option<Fixed>,

    /// Whether it's open in certain countries (`countries`), the form's own
    /// answer to where, which saves as across an area, theirs.
    pub in_countries: bool,
    pub countries: Vec<String>,

    /// How people take part, and whether they'll be outside, which is
    /// asked only of a project done at home or at a place.
    pub ways: BTreeSet<Way>,
    pub outside: Option<Outside>,

    /// When people can take part, and the months of one in season.
    pub when: Option<When>,
    pub months: Months,

    /// Where the place is, for one at a place: where a place picked in the
    /// place search is, or where it was saved pinned; blank for an address
    /// typed by hand, which the save looks up
    /// ([`crate::event::location::pinned_point`]).
    pub latitude: String,
    pub longitude: String,

    /// What was left typed in the place search, never picked or used.
    pub place_query: String,

    /// The area, as GeoJSON.
    pub regions: String,

    /// Dates, as YYYY-MM-DD. When a project began isn't asked: what was
    /// saved stays as it was.
    pub end: String,
    pub promotion_target: String,

    pub promotion_time: Option<Fixed>,

    /// As typed.
    pub total_expense: String,
    pub month_completed: String,
    pub year_completed: String,

    pub part_of: Option<Related>,
    pub associated_projects: Vec<Related>,

    pub references: Vec<Reference>,
    pub investigators: Vec<Investigator>,
    pub resources: Vec<Resource>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ReferenceSubmission {
    #[serde(rename = "type")]
    kind: String,
    label: String,
    url: String,
    citation: String,
    detailed_citation: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct InvestigatorSubmission {
    name: String,
    affiliation: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ResourceSubmission {
    name: String,
    url: String,
}

/// What a submission says besides its texts, flags and lists: the parts
/// read as structure.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Submission {
    exchange: String,
    name: String,
    /// Who it's for, as [`AudienceAnswers::submitted`] reads it.
    limited: String,
    audience_groups: Vec<String>,
    ages: String,
    audience: Vec<String>,
    limited_to: String,
    contact_is_manager: String,
    managers: String,
    image: String,
    tags: String,
    difficulty: String,
    status: String,
    time_per_participation: String,
    location_type: String,
    countries: Vec<String>,
    take_part_outside: String,
    take_part_when: String,
    take_part_months: Vec<String>,
    latitude: String,
    longitude: String,
    place_query: String,
    regions: String,
    end: String,
    promotion_target: String,
    promotion_time: String,
    total_expense: String,
    month_completed: String,
    year_completed: String,
    part_of: Option<RelatedSubmission>,
    associated_projects: BTreeMap<u32, RelatedSubmission>,
    references: BTreeMap<u32, ReferenceSubmission>,
    investigators: BTreeMap<u32, InvestigatorSubmission>,
    resources: BTreeMap<u32, ResourceSubmission>,
}

/// Why a submission couldn't be read at all.
#[derive(Debug, thiserror::Error)]
#[error("the project form's submission couldn't be read: {0}")]
pub struct Unreadable(String);

impl From<Unreadable> for poem::Error {
    fn from(err: Unreadable) -> Self {
        poem::Error::from_string(err.to_string(), poem::http::StatusCode::BAD_REQUEST)
    }
}

impl FormValues {
    /// A new project's form, added through the exchange `exchange` names
    /// (empty for none): active once it's published, as orrery's form starts
    /// one.
    pub fn blank(exchange: String) -> FormValues {
        FormValues {
            exchange,
            status: ProjectStatus::Active.orrery_code().map(Fixed::Code),
            ..FormValues::default()
        }
    }

    pub fn text(&self, text: Text) -> &str {
        self.texts.get(&text).map(String::as_str).unwrap_or("")
    }

    /// Its social media accounts, as typed or saved.
    pub fn accounts(&self) -> Accounts<'_> {
        Accounts {
            facebook: self.text(Text::FacebookPage),
            instagram: self.text(Text::InstagramPage),
            linkedin: self.text(Text::LinkedinPage),
            x: self.text(Text::TwitterName),
        }
    }

    pub fn flag(&self, flag: Flag) -> bool {
        self.flags.contains(&flag)
    }

    /// How people take part, as answered.
    pub fn take_part(&self) -> Ways {
        Ways::chosen(self.ways.iter().copied(), self.outside)
    }

    /// Whether the form asks if people will be outside: for a project
    /// taken part in at home or at a place.
    pub fn asks_outside(&self) -> bool {
        self.take_part().asks_outside()
    }

    /// The answer to where it's done, as the form's radios submit it:
    /// "In certain countries" ([`IN_CERTAIN_COUNTRIES`]) for one in
    /// countries.
    pub fn place_answer(&self) -> Option<String> {
        if self.in_countries {
            Some(IN_CERTAIN_COUNTRIES.to_string())
        } else {
            self.location_type.map(|answer| answer.to_string())
        }
    }

    pub fn list(&self, list: List) -> &[String] {
        self.lists.get(&list).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The key the next row of each list gets, and the next related
    /// project: one past the largest in any. Related ones are shown keyed by
    /// their place, from 1.
    pub fn next_key(&self) -> u32 {
        let related = self.associated_projects.len() as u32;
        self.references
            .iter()
            .map(|row| row.key)
            .chain(self.investigators.iter().map(|row| row.key))
            .chain(self.resources.iter().map(|row| row.key))
            .chain([related])
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The form as `body`, the urlencoded submission, has it.
    pub fn submitted(body: &str) -> Result<FormValues, Unreadable> {
        let submission: Submission = serde_qs::Config::new(5, false)
            .deserialize_str(body)
            .map_err(|err| Unreadable(err.to_string()))?;

        // The text fields, flags and lists are plain `name=value` pairs,
        // read by the fields they're named for: a list's checkboxes are
        // `<list>[]`, and a flag's checkbox is there only when it's ticked.
        let pairs: Vec<(String, String)> =
            serde_urlencoded::from_str(body).map_err(|err| Unreadable(err.to_string()))?;
        let mut texts = BTreeMap::new();
        let mut flags = BTreeSet::new();
        let mut ways = BTreeSet::new();
        let mut lists: BTreeMap<List, Vec<String>> = BTreeMap::new();
        for (name, value) in pairs {
            if let Some(text) = Text::named(&name) {
                texts.insert(text, value);
            } else if let Some(flag) = Flag::named(&name) {
                flags.insert(flag);
            } else if let Some(way) = Way::named(&name) {
                ways.insert(way);
            } else if let Some(list) = name.strip_suffix("[]").and_then(List::named) {
                let value = value.trim();
                let picked = lists.entry(list).or_default();
                if !value.is_empty() && !picked.iter().any(|seen| seen == value) {
                    picked.push(value.to_string());
                }
            }
        }

        Ok(FormValues {
            exchange: submission.exchange.trim().to_string(),
            name: submission.name,
            texts,
            flags,
            lists,
            audience: AudienceAnswers::submitted(
                &submission.limited,
                submission.audience_groups,
                &submission.ages,
                submission.audience,
                submission.limited_to,
            ),
            contact_is_manager: match submission.contact_is_manager.as_str() {
                "yes" => Some(true),
                "no" => Some(false),
                _ => None,
            },
            managers: submission.managers,
            image: submission.image.trim().to_string(),
            tags: submission.tags,
            difficulty: posted_answer(PROJECT_DIFFICULTIES, &submission.difficulty),
            status: posted_answer(PROJECT_STATUSES, &submission.status),
            time_per_participation: submission.time_per_participation.trim().to_string(),
            location_type: match submission.location_type.trim() {
                IN_CERTAIN_COUNTRIES => Some(DONE_IN_A_RANGE),
                answer => posted_answer(PROJECT_LOCATION_TYPES, answer),
            },
            in_countries: submission.location_type.trim() == IN_CERTAIN_COUNTRIES,
            countries: countries_from_saved(&submission.countries.join(",")),
            ways,
            outside: Outside::from_key(submission.take_part_outside.trim()),
            when: When::from_key(submission.take_part_when.trim()),
            months: Months::of(
                submission
                    .take_part_months
                    .iter()
                    .filter_map(|month| month.trim().parse().ok()),
            ),
            latitude: submission.latitude.trim().to_string(),
            longitude: submission.longitude.trim().to_string(),
            place_query: submission.place_query.trim().to_string(),
            regions: submission.regions.trim().to_string(),
            end: submission.end.trim().to_string(),
            promotion_target: submission.promotion_target.trim().to_string(),
            promotion_time: posted_answer(PROJECT_PROMOTION_TIMES, &submission.promotion_time),
            total_expense: submission.total_expense,
            month_completed: submission.month_completed,
            year_completed: submission.year_completed,
            part_of: submission.part_of.and_then(RelatedSubmission::read),
            associated_projects: RelatedSubmission::read_list(&submission.associated_projects),
            references: submission
                .references
                .into_iter()
                .map(|(key, row)| Reference {
                    key,
                    kind: row
                        .kind
                        .trim()
                        .parse()
                        .ok()
                        .and_then(ReferenceType::from_orrery_code),
                    label: row.label,
                    url: row.url,
                    citation: row.citation,
                    detailed_citation: row.detailed_citation,
                })
                .collect(),
            investigators: submission
                .investigators
                .into_iter()
                .map(|(key, row)| Investigator {
                    key,
                    name: row.name,
                    affiliation: row.affiliation,
                })
                .collect(),
            resources: submission
                .resources
                .into_iter()
                .map(|(key, row)| Resource {
                    key,
                    name: row.name,
                    url: row.url,
                })
                .collect(),
        })
    }

    /// The form filled in from `saved`, as someone, staff or not
    /// (`is_staff`), is shown it, its ages asked of `bands`.
    pub fn of_saved(saved: &super::build::Saved, is_staff: bool, bands: &AgeBands) -> FormValues {
        let project = &saved.project;
        let contacts = FlatContacts::of(&project.contacts);
        let date = |at: &Option<common::timestring::TimeString>| {
            at.as_ref()
                .and_then(|at| at.parse::<jiff::Timestamp>().ok())
                .map(|at| {
                    at.to_zoned(jiff::tz::TimeZone::UTC)
                        .strftime("%Y-%m-%d")
                        .to_string()
                })
                .unwrap_or_default()
        };
        let related = |id: &ulid::Ulid| Related::saved(id, &saved.related_names);
        let mut key = 0;
        let mut next_key = || {
            key += 1;
            key
        };

        FormValues {
            exchange: String::new(),
            name: project.name.clone(),
            texts: Text::ALL
                .iter()
                .map(|text| (*text, text.of_saved(project, &contacts)))
                .collect(),
            flags: Flag::ALL
                .iter()
                .copied()
                .filter(|flag| flag.of_saved(project))
                .collect(),
            lists: List::ALL
                .iter()
                .map(|list| (*list, list.of_saved(project)))
                .collect(),
            audience: AudienceAnswers::saved(Described::Project, &project.saved_audience(), bands),
            // A project saved with no contacts at all was never asked.
            contact_is_manager: (!project.contacts.is_empty())
                .then_some(contacts.contact_is_manager),
            managers: saved.manager_emails.join(", "),
            image: project.image.clone(),
            tags: crate::tag::shown_list(project.tags.iter().map(|tag| tag.as_str()), is_staff),
            difficulty: record::difficulty_answer(&project.difficulty),
            status: project.status.orrery_code().map(Fixed::Code),
            time_per_participation: project.time_per_participation.clone(),
            location_type: record::location_answer(&project.location_type),
            // A project in an area that's its countries' is open in them.
            in_countries: record::location_answer(&project.location_type) == Some(DONE_IN_A_RANGE)
                && !project.countries.is_empty(),
            countries: project.countries.clone(),
            ways: Way::ALL
                .into_iter()
                .filter(|way| Ways::of(project).has(*way))
                .collect(),
            outside: project.take_part_outside,
            when: project.take_part_when,
            months: project.take_part_months,
            latitude: saved
                .address
                .coordinates
                .map(|(latitude, _)| latitude.to_string())
                .unwrap_or_default(),
            longitude: saved
                .address
                .coordinates
                .map(|(_, longitude)| longitude.to_string())
                .unwrap_or_default(),
            place_query: String::new(),
            regions: project.regions.clone().unwrap_or_default(),
            end: date(&project.end),
            promotion_target: date(&project.promotion_target),
            promotion_time: Some(record::promotion_answer(project.promotion_time)),
            total_expense: project
                .total_expense
                .map(|amount| amount.to_string())
                .unwrap_or_default(),
            month_completed: project
                .month_completed
                .map(|month| month.to_string())
                .unwrap_or_default(),
            year_completed: project
                .year_completed
                .map(|year| year.to_string())
                .unwrap_or_default(),
            part_of: project.part_of.as_ref().map(related),
            associated_projects: project.associated_projects.iter().map(related).collect(),
            references: saved
                .references
                .iter()
                .map(|reference| Reference {
                    key: next_key(),
                    kind: Some(reference.reference_type),
                    label: reference.label.clone(),
                    url: reference.url.clone(),
                    citation: reference.citation.clone(),
                    detailed_citation: reference.detailed_citation.clone(),
                })
                .collect(),
            investigators: saved
                .investigators
                .iter()
                .map(|investigator| Investigator {
                    key: next_key(),
                    name: investigator.name.clone(),
                    affiliation: investigator.affiliation.clone(),
                })
                .collect(),
            resources: project
                .participant_files
                .iter()
                .map(|file| Resource {
                    key: next_key(),
                    name: file.name.clone(),
                    url: file.url.clone(),
                })
                .collect(),
        }
    }
}
