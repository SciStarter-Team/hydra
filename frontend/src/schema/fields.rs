//! What the project and event forms save, field by field, as the schema
//! page describes it and the v1 API takes it: each field by the key it's
//! saved under, the words the form asks for it in, what it holds, whether
//! the form insists on it, how the API endpoint takes it ([`Api`]), and the
//! kind of value it is ([`Kind`]), which the endpoints read it by. So the
//! page and the API can't disagree about what a field is.
//!
//! The prose is orrery's (`src/schema/fields.rs`), which Daniel edited,
//! kept word for word but where hydra differs. The answers a field offers
//! aren't written here: the page reads them from the field's [`Kind`].
//!
//! Prose here is plain text, with `code` in backticks (`super::prose`).

use crate::{
    add::{
        related::Finds,
        words::{PRESENTER_LABEL, description_label, webpage_label},
    },
    api::fields::{Fixed, FixedAnswers, Kind, Listing},
    choice::ChoiceList,
    project::{
        field::{
            DATA_ACCESS_VOCABULARY, DATA_AGGREGATION_VOCABULARY, DATA_CONSENT_VOCABULARY,
            DIFFICULTY_VOCABULARY, INTENDED_OUTCOMES_VOCABULARY, PARTICIPATION_TASKS_VOCABULARY,
            PRACTICES_VOCABULARY, SPONSORS_VOCABULARY, STAKEHOLDERS_VOCABULARY,
            TIME_PER_PARTICIPATION,
        },
        location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE},
        where_and_how::{MONTHS, Outside, When},
    },
    rewrite::Described,
    social_accounts::Account,
};

/// Whether the form insists on a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Required {
    Yes,

    /// Only in the case described.
    When(&'static str),

    No,
}

/// How the API endpoint takes a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// Under the same key, with the same kind of value.
    Same,

    /// As described: under another key, or in another form.
    Differs(&'static str),

    /// Not at all: a record sent through the API goes without it.
    Not,
}

/// One field.
#[derive(Debug, Clone, Copy)]
pub struct Field {
    /// What it's saved under, which the API's key is too, unless [`Api`]
    /// says otherwise.
    pub key: &'static str,

    /// What the form calls it; `None` for what only the API takes.
    pub label: Option<&'static str>,

    /// What it holds.
    pub holds: &'static str,

    pub required: Required,

    /// What it's for, and what the form asks of it.
    pub about: &'static str,

    pub api: Api,

    /// The kind of value it is, which the API reads it as and the page
    /// lists the answers of; [`Kind::Special`] for one its endpoint reads
    /// in a way of its own.
    pub kind: Kind,
}

/// A part of the form, with the fields it asks for, in its order.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    /// Its anchor on the page, under its kind's.
    pub id: &'static str,
    pub title: &'static str,
    pub fields: &'static [Field],
}

/// The kinds of record the API adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    Project,
    Event,
}

impl Record {
    pub fn noun(self) -> &'static str {
        match self {
            Record::Project => "project",
            Record::Event => "event",
        }
    }

    pub fn with_article(self) -> &'static str {
        match self {
            Record::Project => "a project",
            Record::Event => "an event",
        }
    }
}

/// What a kind of record is made of, and how one is sent.
#[derive(Debug, Clone, Copy)]
pub struct Schema {
    pub kind: Record,

    /// Where the API takes one.
    pub endpoint: &'static str,

    /// How the endpoint works, a paragraph each.
    pub sending: &'static [&'static str],

    /// How a record sent through the API differs from one added through
    /// the form, whatever is sent.
    pub differences: &'static [&'static str],

    pub sections: &'static [Section],

    /// What the API takes for those already sending it, though the form
    /// doesn't ask for it and the schema page doesn't list it.
    pub unlisted: &'static [Field],

    /// A request adding one, as JSON.
    pub example: &'static str,
}

impl Schema {
    /// Its anchor on the page.
    pub fn id(&self) -> &'static str {
        self.kind.noun()
    }

    pub fn title(&self) -> &'static str {
        match self.kind {
            Record::Project => "Projects",
            Record::Event => "Events",
        }
    }

    /// Its fields, in the order shown, then those that aren't listed.
    pub fn fields(&self) -> impl Iterator<Item = &'static Field> + use<> {
        self.sections
            .iter()
            .flat_map(|section| section.fields.iter())
            .chain(self.unlisted)
    }

    /// Its field `key`.
    pub fn field(&self, key: &str) -> Option<&'static Field> {
        self.fields().find(|field| field.key == key)
    }

    /// The field the API takes under `key`, if it takes one.
    pub fn sent(&self, key: &str) -> Option<&'static Field> {
        self.field(key).filter(|field| field.api != Api::Not)
    }
}

/// A field the form doesn't ask for, which the API alone takes.
const fn api_only(
    key: &'static str,
    holds: &'static str,
    required: Required,
    about: &'static str,
    kind: Kind,
) -> Field {
    Field {
        key,
        label: None,
        holds,
        required,
        about,
        api: Api::Same,
        kind,
    }
}

/// A project's status, by the code the form saves.
pub const PROJECT_STATUSES: FixedAnswers = &[
    (Fixed::Code(0), "Pending"),
    (Fixed::Code(1), "Active"),
    (Fixed::Code(2), "Periodically Active"),
    (Fixed::Code(3), "Hiatus"),
    (Fixed::Code(4), "Complete"),
    (Fixed::Code(5), "Hidden"),
];

/// How hard a project is, by the code the form saves.
pub const PROJECT_DIFFICULTIES: FixedAnswers = &[
    (Fixed::Code(1), DIFFICULTY_VOCABULARY[0]),
    (Fixed::Code(2), DIFFICULTY_VOCABULARY[1]),
    (Fixed::Code(3), DIFFICULTY_VOCABULARY[2]),
];

/// A project done anywhere.
pub const DONE_ANYWHERE: Fixed = Fixed::Word("ANY");

/// A project done across an area, its `regions`.
pub const DONE_IN_A_RANGE: Fixed = Fixed::Word("NEAR");

/// A project done at its address.
pub const DONE_AT_AN_ADDRESS: Fixed = Fixed::Word("AT");

/// Where a project happens. Each is saved here as what it means.
pub const PROJECT_LOCATION_TYPES: FixedAnswers = &[
    (DONE_ANYWHERE, ANYWHERE),
    (DONE_IN_A_RANGE, IN_A_RANGE),
    (DONE_AT_AN_ADDRESS, AT_AN_ADDRESS),
];

/// Whether people will be outside, for a project done at home or at a
/// place ([`Outside`]).
pub const PROJECT_OUTSIDE: FixedAnswers = &[
    (Fixed::Word(Outside::Yes.key()), Outside::Yes.label()),
    (
        Fixed::Word(Outside::SomeOfTheTime.key()),
        Outside::SomeOfTheTime.label(),
    ),
    (Fixed::Word(Outside::No.key()), Outside::No.label()),
];

/// When people can take part in a project ([`When`]).
pub const PROJECT_WHEN: FixedAnswers = &[
    (Fixed::Word(When::Anytime.key()), When::Anytime.label()),
    (Fixed::Word(When::Schedule.key()), When::Schedule.label()),
    (Fixed::Word(When::Season.key()), When::Season.label()),
    (Fixed::Word(When::Nature.key()), When::Nature.label()),
];

/// The months a project may be in season, by number.
pub const PROJECT_MONTHS: FixedAnswers = &[
    (Fixed::Code(1), MONTHS[0]),
    (Fixed::Code(2), MONTHS[1]),
    (Fixed::Code(3), MONTHS[2]),
    (Fixed::Code(4), MONTHS[3]),
    (Fixed::Code(5), MONTHS[4]),
    (Fixed::Code(6), MONTHS[5]),
    (Fixed::Code(7), MONTHS[6]),
    (Fixed::Code(8), MONTHS[7]),
    (Fixed::Code(9), MONTHS[8]),
    (Fixed::Code(10), MONTHS[9]),
    (Fixed::Code(11), MONTHS[10]),
    (Fixed::Code(12), MONTHS[11]),
];

/// A project SciStarter may promote at any time.
pub const PROMOTE_ANYTIME: Fixed = Fixed::Word("ANYTIME");

/// A project SciStarter doesn't promote.
pub const PROMOTE_NEVER: Fixed = Fixed::Word("NEVER");

/// A project SciStarter would rather promote on its `promotion_target`.
pub const PROMOTE_ON_TARGET: Fixed = Fixed::Word("SPECIFIC");

/// When SciStarter may promote a project.
pub const PROJECT_PROMOTION_TIMES: FixedAnswers = &[
    (PROMOTE_ANYTIME, "Promote at any time"),
    (PROMOTE_NEVER, "Do not promote"),
    (PROMOTE_ON_TARGET, "Prefer promotion on the target date"),
];

/// Where an event happens.
pub const EVENT_LOCATION_TYPES: FixedAnswers = &[
    (Fixed::Word("ANY"), "Anywhere"),
    (Fixed::Word("AT"), "At an address"),
    (Fixed::Word("NEAR"), "At a location or range"),
];

/// Whether people must register for an event.
pub const EVENT_REGISTRATIONS: FixedAnswers = &[
    (Fixed::Word("required"), "Required"),
    (Fixed::Word("none"), "Not needed"),
    (Fixed::Word("optional"), "Optional"),
];

/// What attending an event costs.
pub const EVENT_ADMISSIONS: FixedAnswers = &[
    (Fixed::Word("free"), "Free"),
    (Fixed::Word("paid"), "Paid"),
    (Fixed::Word("donation"), "Suggested donation"),
];

const LINE: &str = "One line of text";
const PARAGRAPHS: &str = "Text, with a blank line between paragraphs";
const LINK: &str = "A URL, starting with https:// or http://";
/// A social media page: Facebook's or LinkedIn's.
const PAGE: &str = "The page's URL on the network, with or without https://";
/// A social media account named by a handle: Instagram's or X's.
const HANDLE: &str = "A name, such as @yourname, or the profile's URL";
/// What the first of a form's social media accounts says of them all.
const SOCIAL_ABOUT: &str = "Its social media accounts, under Social media, which people sharing it on social media can mention it by.";
const EMAIL: &str = "An email address";
const YES_OR_NO: &str = "`true` or `false`";
const IDS: &str = "A list of ids from the table below";

/// Who a project or an event is for, asked alike of both
/// ([`crate::audience`]).
const WHO: Section = Section {
    id: "who",
    title: crate::audience::WHO_TITLE,
    fields: &[
        Field {
            key: "specific_audience",
            label: Some(crate::audience::SPECIFIC_AUDIENCES),
            holds: YES_OR_NO,
            required: Required::No,
            about: "Whether it's meant for specific audiences, rather than open to everyone. Sent without it, a record that names audiences, in `audience_groups` or in `limited_to`, is taken to be for them.",
            api: Api::Same,
            kind: Kind::Flag,
        },
        Field {
            key: "audience_groups",
            label: Some(crate::audience::GROUPS_LEGEND),
            holds: IDS,
            required: Required::When(
                "it's for specific audiences and `limited_to` doesn't say who",
            ),
            about: "The audiences it's meant for; kept only for a record for specific audiences. Choosing Other asks for `limited_to` to say who.",
            api: Api::Same,
            kind: Kind::Listed {
                from: Listing::Choice(ChoiceList::AudienceGroup),
                max: None,
            },
        },
        Field {
            key: "audience",
            label: Some("What ages is it suitable for?"),
            holds: IDS,
            required: Required::Yes,
            about: "Every age group it suits. A new record open to everyone sent without any is taken to suit every age. The retired values Adults and Families are taken as every age group from 18, and every age group.",
            api: Api::Same,
            kind: Kind::Listed {
                from: Listing::Choice(ChoiceList::Audience),
                max: None,
            },
        },
        Field {
            key: "limited_to",
            label: Some(crate::audience::DETAILS_LABEL),
            holds: "Text, up to 140 characters",
            required: Required::No,
            about: "More about who it's for, such as \"Members only, others welcome\", whether or not it's open to everyone.",
            api: Api::Same,
            kind: Kind::Text {
                limit: Some(crate::audience::DETAILS_LIMIT),
            },
        },
    ],
};

pub const PROJECT: Schema = Schema {
    kind: Record::Project,
    endpoint: "POST https://scistarter.org/api/project/add",
    sending: &[
        "POST a JSON object with your API key in `key`, your `guid` for the project, and any of the fields below, each under its own key unless the field says otherwise. To update the project, send the same `guid` again with the same API key: the fields you send are changed, and the ones you leave out stay as they were.",
        "For a field whose values come from a list, send each value by its id or by its name, as shown in the field's table. Send dates as `\"YYYY-MM-DD\"`.",
        "SciStarter staff review a new project before it's published, just like one added through the form.",
        "If a value doesn't fit its field, such as a link that isn't a full URL, the request is rejected: you get an error with `field` naming the field, and nothing is saved. Other than that, the API only requires `goal` and `task`. It doesn't enforce the rest of the form's requirements, so if you want your project to look like it came in through the form, send everything the form would.",
        "A successful response includes the project's `project_slug`. Keys the API doesn't recognize are listed in `ignored`, and values it dropped, such as a name that isn't in a field's list, are listed by field in `left_out`. Everything else is saved.",
    ],
    differences: &[
        "Your API key's account owns and manages the project. If `admin_email_hashes` names a SciStarter account, that account owns it instead, and your API key's account is added as a manager.",
        "If your API key is tied to an umbrella project, every project you send becomes part of it, regardless of `part_of`. This is a special arrangement; ask info@scistarter.org if you'd like it set up.",
        "You can't change a project that was first added through the form: the API accepts what you send for it, but doesn't save it.",
    ],
    sections: &[
        Section {
            id: "identity",
            title: "Identifying your project",
            fields: &[
                api_only(
                    "key",
                    "Your API key",
                    Required::Yes,
                    "Ask SciStarter for one. Its account owns the projects you add with it.",
                    Kind::Special,
                ),
                api_only(
                    "guid",
                    "A UUID, ideally version 5",
                    Required::Yes,
                    "Your own ID for the project. Use the same one every time you send it. PPSR Core's `ProjectGUID` works too.",
                    Kind::Special,
                ),
                api_only(
                    "scistarter_id",
                    "A number: the project's SciStarter id",
                    Required::No,
                    "Use this instead of `guid` to update a project that's already on SciStarter. Prefer `guid` when you can.",
                    Kind::Special,
                ),
                api_only(
                    "origin",
                    LINE,
                    Required::No,
                    "Who's sending the project, such as your organization's name. PPSR Core's `ProjectDataProvider` works too.",
                    Kind::Special,
                ),
                Field {
                    key: "name",
                    label: Some("Project name"),
                    holds: LINE,
                    required: Required::Yes,
                    about: "",
                    api: Api::Differs("`name`, or PPSR Core's `ProjectName`."),
                    kind: Kind::Text { limit: None },
                },
            ],
        },
        Section {
            id: "when-where",
            title: "Where, when and how",
            fields: &[
                Field {
                    key: "take_part_online",
                    label: Some("Online"),
                    holds: YES_OR_NO,
                    required: Required::When("none of the other three ways is"),
                    about: "One of the four answers to \"How do people take part?\": on a computer or phone, with no travel. The form asks for at least one.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "take_part_at_home",
                    label: Some("At home, offline"),
                    holds: YES_OR_NO,
                    required: Required::When("none of the other three ways is"),
                    about: "In the yard, at a window, in the kitchen, or with a backyard gauge.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "take_part_outdoors",
                    label: Some("Outdoors on their own"),
                    holds: YES_OR_NO,
                    required: Required::When("none of the other three ways is"),
                    about: "Wherever people are, within the project's area.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "take_part_at_a_place",
                    label: Some("At a specific place or event"),
                    holds: YES_OR_NO,
                    required: Required::When("none of the other three ways is"),
                    about: "A site, trip or session people go to.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "take_part_outside",
                    label: Some("Will people be outside?"),
                    holds: "One of the values below",
                    required: Required::When("people take part at home or at a specific place"),
                    about: "Asked only of a project done at home or at a place.",
                    api: Api::Same,
                    kind: Kind::Fixed(PROJECT_OUTSIDE),
                },
                Field {
                    key: "activities",
                    label: Some("Related activities"),
                    holds: IDS,
                    required: Required::No,
                    about: "What people can be doing when they take part, such as hiking or fishing.",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Choice(ChoiceList::Activity),
                        max: None,
                    },
                },
                Field {
                    key: "location_type",
                    label: Some("Where can people do this project?"),
                    holds: "One of the values below",
                    required: Required::Yes,
                    about: "The form's \"In certain countries\" is NEAR, with `countries`.",
                    api: Api::Differs(
                        "`location_type`, as one of the values below. If you leave it out, it's worked out from `regions` and `address`: `\"anywhere\"` means ANY, an area means NEAR, `\"address\"` (or sending `address`) means AT, and `\"online\"` means ANY with `entirely_online` set. A new project with none of these is ANY.",
                    ),
                    kind: Kind::Fixed(PROJECT_LOCATION_TYPES),
                },
                Field {
                    key: "countries",
                    label: Some("Countries"),
                    holds: "A list of two-letter country codes (ISO 3166-1 alpha-2), such as `[\"US\", \"CA\"]`",
                    required: Required::When("the project is in certain countries"),
                    about: "The project's area (`regions`) becomes the countries' shapes, its name (`regions_description`) their names, and `location_type` NEAR. Don't send `regions` with it.",
                    api: Api::Differs(
                        "`countries`: a list of codes, or one line of them separated by commas. A code SciStarter doesn't know is rejected.",
                    ),
                    kind: Kind::Countries,
                },
                Field {
                    key: "regions",
                    label: Some("The project's area, on the map"),
                    holds: "A GeoJSON Polygon or MultiPolygon",
                    required: Required::When("the project takes place across an area (NEAR)"),
                    about: "",
                    api: Api::Differs(
                        "`regions`: a GeoJSON Polygon, MultiPolygon, Feature or FeatureCollection (its areas are merged), as an object or as a JSON string; or one of the words listed under `location_type`. A single point is rejected. PPSR Core's `ProjectCoverageBoundary` works too.",
                    ),
                    kind: Kind::Special,
                },
                Field {
                    key: "regions_description",
                    label: Some("Name of the area"),
                    holds: LINE,
                    required: Required::No,
                    about: "What most people call the area, such as \"Rocky Mountains\".",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "location_description",
                    label: Some("Description of the area"),
                    holds: LINE,
                    required: Required::No,
                    about: "Where the project is, if the map doesn't fully say, such as \"the Eastern Shore of Chesapeake Bay\".",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "location_name",
                    label: Some("Venue name"),
                    holds: LINE,
                    required: Required::No,
                    about: "For a project at a specific address (AT).",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "address",
                    label: Some("Street address"),
                    holds: LINE,
                    required: Required::When(
                        "the project is at a specific address (AT), and has no `city`",
                    ),
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "city",
                    label: Some("City"),
                    holds: LINE,
                    required: Required::When(
                        "the project is at a specific address (AT), and has no `address`",
                    ),
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "state",
                    label: Some("State / Province"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "zip",
                    label: Some("ZIP / Postal code"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "country",
                    label: Some("Country"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "other",
                    label: Some("Other location details"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "location_landuse",
                    label: Some("Types of places"),
                    holds: "One line of text, comma-separated",
                    required: Required::No,
                    about: "The kinds of places people can do the project, such as \"streams, national parks, sports stadiums, cities\".",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "take_part_when",
                    label: Some("When can people take part?"),
                    holds: "One of the values below",
                    required: Required::Yes,
                    about: "A project anyone can do anytime, anywhere in the world, is listed under \"Anywhere, anytime\" in the Project Finder.",
                    api: Api::Same,
                    kind: Kind::Fixed(PROJECT_WHEN),
                },
                Field {
                    key: "take_part_months",
                    label: Some("Months in season"),
                    holds: "A list of month numbers, 1 to 12",
                    required: Required::When("it's in season"),
                    about: "",
                    api: Api::Same,
                    kind: Kind::FixedMany(PROJECT_MONTHS),
                },
                Field {
                    key: "participation_schedule",
                    label: Some("Anything else about timing?"),
                    holds: LINE,
                    required: Required::No,
                    about: "How often you'd like people to take part, or the best time of day.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "end",
                    label: Some("End date"),
                    holds: "A date, saved as noon UTC on that day",
                    required: Required::No,
                    about: "Only if the project has a fixed last day; leave it out if it's ongoing.",
                    api: Api::Same,
                    kind: Kind::Date,
                },
                Field {
                    key: "status",
                    label: Some("Project status"),
                    holds: "One of the values below",
                    required: Required::No,
                    about: "The form defaults to Active for a new project. Hidden keeps the project out of the project finder.",
                    api: Api::Differs(
                        "`status`: a number from the table below, or one of the words `\"active\"`, `\"pending\"` (or `\"starting\"`), `\"hiatus\"` or `\"complete\"`. Any other word is saved as Hidden. PPSR Core's `ProjectStatus` works too.",
                    ),
                    kind: Kind::Coded {
                        answers: PROJECT_STATUSES,
                        words: &[
                            ("starting", 0),
                            ("pending", 0),
                            ("active", 1),
                            ("hiatus", 3),
                            ("complete", 4),
                        ],
                        otherwise: 5,
                        example: "active",
                    },
                },
                Field {
                    key: "month_completed",
                    label: Some("Month completed (1–12)"),
                    holds: "A whole number from 1 to 12",
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Whole { low: 1, high: 12 },
                },
                Field {
                    key: "year_completed",
                    label: Some("Year completed"),
                    holds: "A whole number from 1900 to 2100",
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Whole {
                        low: 1900,
                        high: 2100,
                    },
                },
                api_only(
                    "begin",
                    "A date, saved as noon UTC on that day",
                    Required::No,
                    "When the project began.",
                    Kind::Date,
                ),
                api_only(
                    "entirely_online",
                    YES_OR_NO,
                    Required::No,
                    "Whether the project is done entirely online. Worked out from the four ways of taking part (`take_part_online` and the rest) when you send any of them. Sent without them, the ways are worked out from it.",
                    Kind::Flag,
                ),
                api_only(
                    "indoors",
                    YES_OR_NO,
                    Required::No,
                    "Whether most or all of it can be done indoors. Worked out from the four ways of taking part (`take_part_online` and the rest) when you send any of them. Sent without them, the ways are worked out from it.",
                    Kind::Flag,
                ),
                api_only(
                    "outdoors",
                    YES_OR_NO,
                    Required::No,
                    "Whether most or all of it can be done outdoors. Worked out from the four ways of taking part (`take_part_online` and the rest) when you send any of them. Sent without them, the ways are worked out from it.",
                    Kind::Flag,
                ),
                api_only(
                    "on_demand",
                    YES_OR_NO,
                    Required::No,
                    "Retired: send `take_part_when` instead.",
                    Kind::Flag,
                ),
                api_only(
                    "in_person",
                    YES_OR_NO,
                    Required::No,
                    "Retired: send the four ways of taking part instead.",
                    Kind::Flag,
                ),
            ],
        },
        Section {
            id: "about",
            title: "About your project",
            fields: &[
                Field {
                    key: "image",
                    label: Some("Cover image"),
                    holds: "A JPEG or PNG image",
                    required: Required::Yes,
                    about: crate::component::image_field::COVER_HELP,
                    api: Api::Differs(
                        "`image`, as the image's URL. SciStarter downloads it, and rejects the request if the download fails.",
                    ),
                    kind: Kind::Special,
                },
                Field {
                    key: "image_credit",
                    label: Some("Image source and credit"),
                    holds: LINE,
                    required: Required::No,
                    about: "The photographer, organization, or source. Only use images you have the rights to share; for Creative Commons, include the attribution, such as CC-BY-SA.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "goal",
                    label: Some("Goal"),
                    holds: "Text, up to 64 characters",
                    required: Required::Yes,
                    about: "In a few words, what the project aims to do, such as \"Monitor marine mammals around New York City\".",
                    api: Api::Differs(
                        "`goal`. The API requires it, but doesn't enforce the 64-character limit, so stick to that yourself.",
                    ),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "task",
                    label: Some("Task for the participant"),
                    holds: "Text, up to 64 characters",
                    required: Required::Yes,
                    about: "In a few words, what a participant does, such as \"Collect sightings of marine mammals\".",
                    api: Api::Differs(
                        "`task`. The API requires it, but doesn't enforce the 64-character limit, so stick to that yourself.",
                    ),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "description",
                    label: Some(description_label(Described::Project)),
                    holds: PARAGRAPHS,
                    required: Required::Yes,
                    about: "What the project is about, what people will learn or do, and why they should take part, including what their contributions are used for.",
                    api: Api::Differs("`description`, or PPSR Core's `ProjectDescription`."),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "presenter",
                    label: Some(PRESENTER_LABEL),
                    holds: LINE,
                    required: Required::No,
                    about: "Who runs the project. It's shown publicly.",
                    api: Api::Differs(
                        "`presenter`, or its older name `presenting_org`, or PPSR Core's `ProjectInstitutionName` or `ProjectOrganization`.",
                    ),
                    kind: Kind::Text { limit: None },
                },
            ],
        },
        WHO,
        Section {
            id: "links",
            title: "Project links & sign-up",
            fields: &[
                Field {
                    key: "url",
                    label: Some(webpage_label(Described::Project)),
                    holds: LINK,
                    required: Required::No,
                    about: "",
                    api: Api::Differs("`url`, or PPSR Core's `ProjectURL`."),
                    kind: Kind::Link,
                },
                Field {
                    key: "signup_url",
                    label: Some("Sign-up URL"),
                    holds: LINK,
                    required: Required::No,
                    about: "A direct link where participants can sign up or join.",
                    api: Api::Differs("`signup_url`, or its older name `new_member_url`."),
                    kind: Kind::Link,
                },
                Field {
                    key: "video_url",
                    label: Some("How-to video"),
                    holds: LINK,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "video_label",
                    label: Some("How-to video's title"),
                    holds: LINE,
                    required: Required::No,
                    about: "The text of the link to the video. If it's blank, the link reads \"How to do\" followed by the project's name.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "facebook_page",
                    label: Some("Facebook page"),
                    holds: PAGE,
                    required: Required::No,
                    about: SOCIAL_ABOUT,
                    api: Api::Differs("`facebook_page`, or PPSR Core's `ProjectFacebook`."),
                    kind: Kind::Account(Account::Facebook),
                },
                Field {
                    key: "instagram_page",
                    label: Some("Instagram account"),
                    holds: HANDLE,
                    required: Required::No,
                    about: "Saved as the profile's URL.",
                    api: Api::Same,
                    kind: Kind::Account(Account::Instagram),
                },
                Field {
                    key: "linkedin_page",
                    label: Some("LinkedIn page"),
                    holds: PAGE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Account(Account::LinkedIn),
                },
                Field {
                    key: "twitter_name",
                    label: Some("X account"),
                    holds: HANDLE,
                    required: Required::No,
                    about: "Saved as the bare name, without its @.",
                    api: Api::Differs("`twitter_name`, or PPSR Core's `ProjectTwitter`."),
                    kind: Kind::Account(Account::X),
                },
                api_only(
                    "blog_url",
                    LINK,
                    Required::No,
                    "The project's blog. The form no longer asks for it, but the project's page still links one it has.",
                    Kind::Link,
                ),
            ],
        },
        Section {
            id: "cost",
            title: "Total cost to the participant",
            fields: &[Field {
                key: "total_expense",
                label: Some("Cost in US dollars"),
                holds: "An amount of money, such as 12.50; can't be negative",
                required: Required::No,
                about: "Any fees, equipment, or other costs a participant has to pay.",
                api: Api::Same,
                kind: Kind::Amount,
            }],
        },
        Section {
            id: "taking-part",
            title: "Taking part",
            fields: &[
                Field {
                    key: "how_to_join",
                    label: Some("How to get started"),
                    holds: PARAGRAPHS,
                    required: Required::Yes,
                    about: "The first steps someone takes to join in, such as creating an account or downloading an app.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "time_per_participation",
                    label: Some("How long each time"),
                    holds: "One id from the table below",
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::OneListed(Listing::Vocabulary(TIME_PER_PARTICIPATION)),
                },
                Field {
                    key: "difficulty",
                    label: Some("Difficulty"),
                    holds: "One of the values below",
                    required: Required::No,
                    about: "",
                    api: Api::Differs(
                        "`difficulty`: a number from the table below, or one of the words `\"easy\"`, `\"medium\"` or `\"hard\"` (Difficult). Any other word is saved as Easy.",
                    ),
                    kind: Kind::Coded {
                        answers: PROJECT_DIFFICULTIES,
                        words: &[("medium", 2), ("hard", 3)],
                        otherwise: 1,
                        example: "easy",
                    },
                },
                Field {
                    key: "consent_statement",
                    label: Some("Consent statement"),
                    holds: PARAGRAPHS,
                    required: Required::No,
                    about: "Terms participants must agree to before taking part, if any.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "training_materials",
                    label: Some("Training materials"),
                    holds: LINK,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "classroom_materials",
                    label: Some("Educator's guides"),
                    holds: LINK,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "participant_files",
                    label: Some("Additional resources"),
                    holds: "A list of [name, link] pairs; names must be unique and at most 255 characters",
                    required: Required::No,
                    about: "Data sheets, ID guides and so on, shown on the project's page. The form takes an uploaded JPEG, PNG or PDF, or a link.",
                    api: Api::Differs(
                        "`participant_files`: a list of `[name, link]` pairs, or of `{\"name\": …, \"url\": …}` objects. Send files as links.",
                    ),
                    kind: Kind::Resources,
                },
            ],
        },
        Section {
            id: "need",
            title: "What participants need",
            fields: &[
                Field {
                    key: "materials",
                    label: Some("Materials and instruments"),
                    holds: PARAGRAPHS,
                    required: Required::No,
                    about: "Common materials and any special instruments participants need that the project doesn't provide.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "mobile_app_url_android",
                    label: Some("Android app"),
                    holds: LINK,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "mobile_app_url_ios",
                    label: Some("iOS app"),
                    holds: LINK,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "participation_tasks",
                    label: Some("Participant actions"),
                    holds: IDS,
                    required: Required::No,
                    about: "What the project asks participants to do.",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(PARTICIPATION_TASKS_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "special_skills",
                    label: Some("Special skills"),
                    holds: PARAGRAPHS,
                    required: Required::No,
                    about: "Any special skills needed to take part.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
            ],
        },
        Section {
            id: "discover",
            title: "Help people discover your project",
            fields: &[
                Field {
                    key: "topics",
                    label: Some("Topics"),
                    holds: IDS,
                    required: Required::Yes,
                    about: "The topics that best describe the project.",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Choice(ChoiceList::Topic),
                        max: None,
                    },
                },
                Field {
                    key: "practices",
                    label: Some("Science practices"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(PRACTICES_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "practices_how",
                    label: Some("How participants practice them"),
                    holds: PARAGRAPHS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "tags",
                    label: Some("Tags"),
                    holds: "A list of words or phrases",
                    required: Required::No,
                    about: "Tags starting with `_` or `internal_` are reserved for SciStarter; don't send them.",
                    api: Api::Differs(
                        "`tags`: a list, or a single comma-separated string. Each tag is lowercased, with any `#` at either end dropped. They replace the project's tags, except SciStarter's reserved ones, which are kept; reserved tags you send are dropped and listed in `left_out`.",
                    ),
                    kind: Kind::Tags,
                },
            ],
        },
        Section {
            id: "related",
            title: "Related projects",
            fields: &[
                Field {
                    key: "part_of",
                    label: Some("Part of a larger project"),
                    holds: "A SciStarter project's id",
                    required: Required::No,
                    about: "The umbrella project this one sits under.",
                    api: Api::Differs(
                        "`part_of`: the umbrella project's id. If your API key is tied to an umbrella project, that one is used instead.",
                    ),
                    kind: Kind::Related {
                        many: false,
                        finds: Finds::Projects,
                    },
                },
                Field {
                    key: "associated_projects",
                    label: Some("Related projects"),
                    holds: "A list of SciStarter project ids",
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Related {
                        many: true,
                        finds: Finds::Projects,
                    },
                },
            ],
        },
        Section {
            id: "contact",
            title: "Contact information",
            fields: &[
                Field {
                    key: "contact_name",
                    label: Some("Contact person's name"),
                    holds: LINE,
                    required: Required::Yes,
                    about: "",
                    api: Api::Differs("`contact_name`, or PPSR Core's `ProjectContactName`."),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "contact_affiliation",
                    label: Some("Contact person's affiliation"),
                    holds: LINE,
                    required: Required::No,
                    about: "Their institution, organization, agency, or the like.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "contact_email",
                    label: Some("Contact person's email"),
                    holds: EMAIL,
                    required: Required::Yes,
                    about: "",
                    api: Api::Differs("`contact_email`, or PPSR Core's `ProjectContactEmail`."),
                    kind: Kind::Email,
                },
                Field {
                    key: "contact_phone",
                    label: Some("Contact person's phone"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Differs("`contact_phone`, or PPSR Core's `ProjectContactPhone`."),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "contact_address",
                    label: Some("Contact person's postal address"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Differs("`contact_address`, or PPSR Core's `ProjectContactAddress`."),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "notification_email",
                    label: Some("Notification email"),
                    holds: EMAIL,
                    required: Required::No,
                    about: "Where messages people send the project through SciStarter go, instead of to the contact person.",
                    api: Api::Same,
                    kind: Kind::Email,
                },
                Field {
                    key: "contact_is_manager",
                    label: Some("Is the contact person also the project manager?"),
                    holds: YES_OR_NO,
                    required: Required::Yes,
                    about: "The project manager runs the project and is responsible for it. If the contact isn't the manager, the form also asks for the manager's details.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "additional_contact_name",
                    label: Some("Project manager's name"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Differs(
                        "`additional_contact_name`. PPSR Core's `ProjectCoordinator` names the project's manager only when there's no additional contact.",
                    ),
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "additional_contact_affiliation",
                    label: Some("Project manager's affiliation"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "additional_contact_email",
                    label: Some("Project manager's email"),
                    holds: EMAIL,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Email,
                },
                Field {
                    key: "additional_contact_phone",
                    label: Some("Project manager's phone"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "additional_contact_address",
                    label: Some("Project manager's postal address"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "managers",
                    label: Some("SciStarter accounts that manage this page"),
                    holds: "SciStarter accounts' email addresses, comma-separated",
                    required: Required::No,
                    about: "The accounts that can edit the project. Each address must belong to a SciStarter account.",
                    api: Api::Differs(
                        "`managers`: a list of email addresses, or a single comma-separated string. An address that doesn't belong to a SciStarter account is rejected. The list replaces the project's managers, though your API key's account and the project's owner always stay on. Separately, `admin_email_hashes` takes a list of email addresses, hashed the same way as for recording participation (see the API page), and makes the account it matches the project's owner and a manager.",
                    ),
                    kind: Kind::Special,
                },
            ],
        },
        Section {
            id: "promotion",
            title: "Promoting your project",
            fields: &[
                Field {
                    key: "promotion_time",
                    label: Some("When would you like SciStarter to promote it?"),
                    holds: "One of the values below",
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Fixed(PROJECT_PROMOTION_TIMES),
                },
                Field {
                    key: "promotion_target",
                    label: Some("Preferred date"),
                    holds: "A date, saved as noon UTC on that day",
                    required: Required::When("`promotion_time` is SPECIFIC"),
                    about: "SciStarter usually promotes a project over two weeks.",
                    api: Api::Same,
                    kind: Kind::Date,
                },
                Field {
                    key: "references",
                    label: Some("Media mentions and publications"),
                    holds: "A list of publications, each with a kind, title, link, short citation and full citation; title and link are required",
                    required: Required::No,
                    about: "Blog posts, articles, media coverage, and technical publications about the project from the past five years. Kinds: Blog, Popular publication, Peer reviewed publication, Report, Other media, Other publication, List of media coverage, Publications list.",
                    api: Api::Differs(
                        "`references`: a list of objects, each with `type` (the kind's number: 0 Blog, 1 Popular publication, 2 Peer reviewed publication, 3 Reports, 4 Other media, 5 Other publications, 6 List of media coverage, 7 Publications list), `label` (the title), `url`, `citation` (the short citation) and `detailed_citation`. They replace the project's existing references.",
                    ),
                    kind: Kind::Special,
                },
            ],
        },
        Section {
            id: "research",
            title: "Reputation and research",
            fields: &[
                Field {
                    key: "investigators",
                    label: Some("Principal investigators"),
                    holds: "A list of people, each with a name and affiliation; name is required",
                    required: Required::No,
                    about: "",
                    api: Api::Differs(
                        "`investigators`: a list of objects, each with `name` and `affiliation`. They replace the project's existing investigators.",
                    ),
                    kind: Kind::Special,
                },
                Field {
                    key: "university_affiliation",
                    label: Some("Affiliated university"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "data_results",
                    label: Some("What happens with the data?"),
                    holds: PARAGRAPHS,
                    required: Required::No,
                    about: "Whether the data is made available or anonymized, and what's planned for it in the long term.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "data_license",
                    label: Some("Data license"),
                    holds: PARAGRAPHS,
                    required: Required::No,
                    about: "The terms under which others can use the data.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "data_aggregation",
                    label: Some("Do you provide raw data, or aggregated values?"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(DATA_AGGREGATION_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "data_publication_url",
                    label: Some("Where the data is"),
                    holds: LINK,
                    required: Required::No,
                    about: "Ideally a persistent identifier for a time-stamped, unchanging copy; otherwise the data's repository.",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "metadata_publication_url",
                    label: Some("Where the metadata is"),
                    holds: LINK,
                    required: Required::No,
                    about: "Ideally with a data dictionary full enough for an independent researcher to reproduce the analyses.",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "data_visualization",
                    label: Some("The data can be visualized online"),
                    holds: YES_OR_NO,
                    required: Required::No,
                    about: "Through an online service, such as an OGC Web Map Service.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "data_access",
                    label: Some("How can the data be downloaded?"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(DATA_ACCESS_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "data_consent",
                    label: Some("How do you manage participants' informed consent?"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(DATA_CONSENT_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "intended_outcomes",
                    label: Some("Intended outcomes"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(INTENDED_OUTCOMES_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "outcome_other",
                    label: Some("Other intended outcomes"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "sponsors",
                    label: Some("Sponsors"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(SPONSORS_VOCABULARY),
                        max: None,
                    },
                },
                Field {
                    key: "stakeholders",
                    label: Some("Stakeholders"),
                    holds: IDS,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Vocabulary(STAKEHOLDERS_VOCABULARY),
                        max: None,
                    },
                },
            ],
        },
    ],
    unlisted: &[],
    example: r#"{
  "key": "your API key",
  "guid": "5f6b2a4e-3c1d-5e8f-9a7b-2c4d6e8f0a1b",
  "origin": "Example Network",
  "name": "Backyard Bee Count",
  "goal": "Map where native bees live",
  "task": "Photograph bees visiting flowers",
  "description": "Native bees are in decline.\n\nPhotograph the bees in your garden and help us map them.",
  "image": "https://example.org/images/bee.jpg",
  "image_credit": "Photo: Example Network, CC-BY",
  "presenter": "Example University",
  "specific_audience": false,
  "audience": ["Ages 10–12", "Ages 13–17", "Ages 18–24", "Ages 25–34", "Ages 35–64", "Ages 65+"],
  "limited_to": "Children under 13 take part with an adult",
  "how_to_join": "Sign up on our website, then photograph bees for ten minutes.",
  "signup_url": "https://example.org/join",
  "difficulty": "easy",
  "regions": "anywhere",
  "take_part_at_home": true,
  "take_part_outdoors": true,
  "take_part_outside": "yes",
  "take_part_when": "season",
  "take_part_months": [4, 5, 6, 7, 8, 9],
  "status": "active",
  "topics": ["Insects & Pollinators", "Nature & Outdoors"],
  "activities": ["On a walk, run"],
  "tags": ["bees", "pollinators"],
  "url": "https://example.org/bees",
  "contact_name": "Jane Doe",
  "contact_affiliation": "Example University",
  "contact_email": "bees@example.org",
  "participant_files": [["Bee identification guide", "https://example.org/bee-guide.pdf"]],
  "investigators": [{"name": "Jane Doe", "affiliation": "Example University"}]
}"#,
};

pub const EVENT: Schema = Schema {
    kind: Record::Event,
    endpoint: "POST https://scistarter.org/api/event/add",
    sending: &[
        "POST a JSON object with your API key in `key`, your `guid` for the event, and any of the fields below, each under its own key unless the field says otherwise. To update the event, send the same `guid` again with the same API key: the fields you send are changed, and the ones you leave out stay as they were.",
        "For a field whose values come from a list, send each value by its id or by its name, as shown in the field's table. Send a timestamp as milliseconds since 1970-01-01 UTC, which is how the form saves it, or as an ISO 8601 date and time, such as `\"2027-04-18T10:00:00-04:00\"`; without an offset, it's taken as UTC.",
        "The event is saved just as the form would save it: your API key's account owns it and is its contact, an event sent without ages gets SciStarter's default ages, and SciStarter staff review a new event before it's published.",
        "If a value doesn't fit its field, such as a link that isn't a full URL, the request is rejected: you get an error with `field` naming the field, and nothing is saved. Other than that, the API only requires `guid`. It doesn't enforce the form's requirements, so if you want your event to look like it came in through the form, send everything the form would.",
        "A successful response includes the event's `slug`. Keys the API doesn't recognize are listed in `ignored`, and values it dropped, such as a name that isn't in a field's list, are listed by field in `left_out`. Everything else is saved.",
    ],
    differences: &[
        "You can't send `publish`: an update leaves the event published or unpublished, as it was.",
        "A new event sent without `location_type` is treated as happening anywhere (ANY).",
    ],
    sections: &[
        Section {
            id: "identity",
            title: "Identifying your event",
            fields: &[
                api_only(
                    "key",
                    "Your API key",
                    Required::Yes,
                    "Ask SciStarter for one. Its account owns the events you add with it.",
                    Kind::Special,
                ),
                api_only(
                    "guid",
                    "A UUID, ideally version 5",
                    Required::Yes,
                    "Your own ID for the event. Use the same one every time you send it.",
                    Kind::Special,
                ),
                api_only(
                    "origin",
                    LINE,
                    Required::No,
                    "Who's sending the event, such as your organization's name. A new event sent without it gets \"API\".",
                    Kind::Text { limit: None },
                ),
                Field {
                    key: "name",
                    label: Some("Event name"),
                    holds: LINE,
                    required: Required::Yes,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "publish",
                    label: Some("Published"),
                    holds: YES_OR_NO,
                    required: Required::No,
                    about: "The form only shows this once staff have published the event, so you can pull it from the listings if it's cancelled or postponed.",
                    api: Api::Not,
                    kind: Kind::Flag,
                },
            ],
        },
        Section {
            id: "when-where",
            title: "When and where",
            fields: &[
                Field {
                    key: "begin",
                    label: Some("Date and start time"),
                    holds: "A timestamp: milliseconds since 1970-01-01 UTC",
                    required: Required::Yes,
                    about: "When the event starts. An event can have up to 20 dates: the starts go in `begin`, `begin1`, `begin2` … `begin19`, and each one's end goes in the `end` with the same number. Keep them in date order, with the earliest in `begin`. The form asks for each date's time zone and saves it as a timestamp. It won't take a date that has already passed, and it can repeat a date daily, weekly, every two weeks or monthly, up to a date you choose.",
                    api: Api::Differs(
                        "`begin`, `begin1` … `begin19`. When you update an event, the dates it already has fill those slots in date order, so `begin1` is its second-earliest date. Send a slot's `begin` empty to remove that date.",
                    ),
                    kind: Kind::Moment,
                },
                Field {
                    key: "end",
                    label: Some("End date and time"),
                    holds: "A timestamp: milliseconds since 1970-01-01 UTC",
                    required: Required::Yes,
                    about: "When the matching `begin` date ends; no earlier than it starts. The form saves a date with no end time with its end equal to its start, so for one of those, send `end` equal to `begin`.",
                    api: Api::Differs(
                        "`end`, `end1` … `end19`. An `end` before its `begin` is rejected. If you send a `begin` without its `end` for a date that has no end yet, the end is set equal to the start, just as the form saves a date with no end time; a date that already has one keeps it.",
                    ),
                    kind: Kind::Moment,
                },
                Field {
                    key: "location_type",
                    label: Some("How will people attend? Where does it take place?"),
                    holds: "One of the values below",
                    required: Required::Yes,
                    about: "How the form saves each choice: in person at one place is AT; virtual is ANY with `entirely_online` true (plus Online in `event_type`); in person across an area is NEAR; in person anywhere in the world is ANY with `entirely_online` false.",
                    api: Api::Same,
                    kind: Kind::Fixed(EVENT_LOCATION_TYPES),
                },
                Field {
                    key: "entirely_online",
                    label: Some("Virtual"),
                    holds: YES_OR_NO,
                    required: Required::Yes,
                    about: "`true` for a virtual event, `false` otherwise.",
                    api: Api::Same,
                    kind: Kind::Flag,
                },
                Field {
                    key: "location_name",
                    label: Some("Venue name"),
                    holds: LINE,
                    required: Required::No,
                    about: "For an event at one place (AT). Otherwise, leave it and the address fields blank.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "address",
                    label: Some("Street address"),
                    holds: LINE,
                    required: Required::When("the event is at one place (AT), and has no `city`"),
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "city",
                    label: Some("City"),
                    holds: LINE,
                    required: Required::When(
                        "the event is at one place (AT), and has no `address`",
                    ),
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "state",
                    label: Some("State / Province"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "zip",
                    label: Some("ZIP / Postal code"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "country",
                    label: Some("Country"),
                    holds: LINE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "point",
                    label: Some("The place picked from the map's search"),
                    holds: "A point (longitude and latitude)",
                    required: Required::No,
                    about: "Where the venue is, for an event at one place (AT). If it's missing, SciStarter looks it up from the address. The point also sets the event's time zone.",
                    api: Api::Differs(
                        "`point`, as a GeoJSON Point: `{\"type\": \"Point\", \"coordinates\": [longitude, latitude]}`.",
                    ),
                    kind: Kind::Point,
                },
                Field {
                    key: "regions",
                    label: Some("The area, on the map"),
                    holds: "A GeoJSON Polygon or MultiPolygon",
                    required: Required::No,
                    about: "For an event across an area (NEAR); leave it out otherwise.",
                    api: Api::Differs(
                        "`regions`: a GeoJSON Polygon or MultiPolygon, or a Feature or FeatureCollection containing them, as an object or as a JSON string.",
                    ),
                    kind: Kind::Area,
                },
                Field {
                    key: "location_description",
                    label: Some("Location note"),
                    holds: LINE,
                    required: Required::When("the event is across an area (NEAR)"),
                    about: "The area the event covers, or a note like \"meet at the north entrance\". Blank for a virtual event.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
            ],
        },
        Section {
            id: "about",
            title: "About your event",
            fields: &[
                Field {
                    key: "image_url",
                    label: Some("Cover image"),
                    holds: "An image URL",
                    required: Required::Yes,
                    about: "A JPEG or PNG. A wide one at least 1200 pixels across looks best, since cards show only the middle of a tall one. The form takes either an upload, saved in `image`, or a link, saved here.",
                    api: Api::Differs(
                        "`image_url`. Or send an image's URL as `image` instead: SciStarter downloads the image and saves it as though it had been uploaded. If the download fails, the request is rejected.",
                    ),
                    kind: Kind::Link,
                },
                Field {
                    key: "image_credit",
                    label: Some("Image source and credit"),
                    holds: LINE,
                    required: Required::No,
                    about: "The photographer, organization, or source. Only use images you have the rights to share; for Creative Commons, include the attribution, such as CC-BY-SA.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "description",
                    label: Some(description_label(Described::Event)),
                    holds: PARAGRAPHS,
                    required: Required::Yes,
                    about: "What the event is about, what people will learn or do, and why they should attend. Include anything people need to know to take part, such as where to meet or what to bring.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
                Field {
                    key: "presenter",
                    label: Some(PRESENTER_LABEL),
                    holds: LINE,
                    required: Required::No,
                    about: "Who's hosting the event. It's shown publicly.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
            ],
        },
        WHO,
        Section {
            id: "links",
            title: "Event links & registration",
            fields: &[
                Field {
                    key: "url",
                    label: Some(webpage_label(Described::Event)),
                    holds: LINK,
                    required: Required::When("the event is virtual and has no `ticket_url`"),
                    about: "The official webpage with more about the event.",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                Field {
                    key: "registration",
                    label: Some("Registration required?"),
                    holds: "One of the values below",
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Fixed(EVENT_REGISTRATIONS),
                },
                Field {
                    key: "ticket_url",
                    label: Some("Registration or ticket URL"),
                    holds: LINK,
                    required: Required::When("`registration` is \"required\""),
                    about: "Where people register, RSVP, or get tickets.",
                    api: Api::Same,
                    kind: Kind::Link,
                },
                api_only(
                    "ticketing_begins",
                    "A timestamp: milliseconds since 1970-01-01 UTC",
                    Required::No,
                    "When registration opens. The form no longer asks for it, and the event's page doesn't show it.",
                    Kind::Moment,
                ),
                Field {
                    key: "facebook_page",
                    label: Some("Facebook page"),
                    holds: PAGE,
                    required: Required::No,
                    about: SOCIAL_ABOUT,
                    api: Api::Same,
                    kind: Kind::Account(Account::Facebook),
                },
                Field {
                    key: "instagram_page",
                    label: Some("Instagram account"),
                    holds: HANDLE,
                    required: Required::No,
                    about: "Saved as the profile's URL.",
                    api: Api::Same,
                    kind: Kind::Account(Account::Instagram),
                },
                Field {
                    key: "linkedin_page",
                    label: Some("LinkedIn page"),
                    holds: PAGE,
                    required: Required::No,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Account(Account::LinkedIn),
                },
                Field {
                    key: "twitter_name",
                    label: Some("X account"),
                    holds: HANDLE,
                    required: Required::No,
                    about: "Saved as the bare name, without its @.",
                    api: Api::Same,
                    kind: Kind::Account(Account::X),
                },
            ],
        },
        Section {
            id: "admission",
            title: "Admission",
            fields: &[
                Field {
                    key: "admission",
                    label: Some("Admission"),
                    holds: "One of the values below",
                    required: Required::Yes,
                    about: "",
                    api: Api::Same,
                    kind: Kind::Fixed(EVENT_ADMISSIONS),
                },
                Field {
                    key: "cost",
                    label: Some("Admission price, or suggested donation amount"),
                    holds: LINE,
                    required: Required::When("`admission` is \"paid\""),
                    about: "The price as people should read it, such as \"$10 per person\". Optional for a suggested donation; blank for a free event.",
                    api: Api::Same,
                    kind: Kind::Text { limit: None },
                },
            ],
        },
        Section {
            id: "discover",
            title: "Help people discover your event",
            fields: &[
                Field {
                    key: "topics",
                    label: Some("Topics"),
                    holds: IDS,
                    required: Required::Yes,
                    about: "The topics that best describe the event.",
                    api: Api::Same,
                    kind: Kind::Listed {
                        from: Listing::Choice(ChoiceList::Topic),
                        max: Some(crate::event::TOPIC_LIMIT),
                    },
                },
                Field {
                    key: "event_type",
                    label: Some("Event format, kind of venue, and featured programs"),
                    holds: IDS,
                    required: Required::No,
                    about: "The form asks three separate questions that all save to this one list. Only an event at one place (AT) gets a kind of venue, and at most one. Nobody picks Online: it's there exactly when the event is virtual.",
                    api: Api::Differs(
                        "`event_type`. Online is added or removed to match `location_type` and `entirely_online`, and a kind of venue is only kept for an event at one place (AT). Anything you send that doesn't fit is dropped and listed in `left_out`. More than one kind of venue is rejected.",
                    ),
                    kind: Kind::Listed {
                        from: Listing::EventTypes,
                        max: None,
                    },
                },
                Field {
                    key: "tags",
                    label: Some("Tags"),
                    holds: "A list of words or phrases",
                    required: Required::No,
                    about: "Tags starting with `_` or `internal_` are reserved for SciStarter; don't send them.",
                    api: Api::Differs(
                        "`tags`: a list, or a single comma-separated string. Each tag is lowercased, with any `#` at either end dropped. They replace the event's tags, except SciStarter's reserved ones, which are kept; reserved tags you send are dropped and listed in `left_out`.",
                    ),
                    kind: Kind::Tags,
                },
            ],
        },
        Section {
            id: "related",
            title: "Related projects and events",
            fields: &[
                Field {
                    key: "projects",
                    label: Some("Related projects"),
                    holds: "A list of SciStarter project ids",
                    required: Required::No,
                    about: "SciStarter projects related to the event, where attendees can take part in citizen science. The event's page links to them.",
                    api: Api::Same,
                    kind: Kind::Related {
                        many: true,
                        finds: Finds::Projects,
                    },
                },
                Field {
                    key: "part_of",
                    label: Some("Part of a larger event"),
                    holds: "A SciStarter event's id",
                    required: Required::No,
                    about: "The campaign, series or festival the event belongs to. The event's page links to it, and its page lists the events part of it. An event can't be part of itself, or of an event that's part of it.",
                    api: Api::Same,
                    kind: Kind::Related {
                        many: false,
                        finds: Finds::Events,
                    },
                },
            ],
        },
    ],
    unlisted: &[api_only(
        "how_to_join",
        PARAGRAPHS,
        Required::No,
        "",
        Kind::Text { limit: None },
    )],
    example: r#"{
  "key": "your API key",
  "guid": "0b8e7f6a-5d4c-5b3a-8e2f-1a0b9c8d7e6f",
  "origin": "Example Network",
  "name": "Spring Bee Walk",
  "begin": "2027-04-18T10:00:00-04:00",
  "end": "2027-04-18T12:00:00-04:00",
  "location_type": "AT",
  "entirely_online": false,
  "location_name": "Riverside Park",
  "address": "100 River Road",
  "city": "Springfield",
  "state": "IL",
  "zip": "62701",
  "country": "United States",
  "point": {"type": "Point", "coordinates": [-89.65, 39.80]},
  "location_description": "Meet at the north entrance.",
  "image_url": "https://example.org/images/bee-walk.jpg",
  "image_credit": "Photo: Example Network, CC-BY",
  "description": "Join us for a guided walk to find and photograph native bees.\n\nBring a phone or camera. No experience needed.",
  "presenter": "Example Network",
  "specific_audience": true,
  "audience_groups": ["Girl Scouts"],
  "audience": ["Ages 6–9", "Ages 10–12"],
  "limited_to": "Troop leaders welcome too",
  "url": "https://example.org/bee-walk",
  "registration": "optional",
  "ticket_url": "https://example.org/bee-walk/rsvp",
  "admission": "free",
  "topics": [16, 21],
  "event_type": [187],
  "tags": ["bees", "pollinators"]
}"#,
};

/// Both kinds, in the order the page shows them.
pub const SCHEMAS: &[Schema] = &[PROJECT, EVENT];
