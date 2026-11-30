use anyhow::Error;
use common::{message::user::BasicInfo, service::log_activity, shared::db, timestring::TimeString};
use jiff::{Zoned, tz::TimeZone};
use poem::{
    IntoResponse, handler,
    web::{Html, Path, Query},
};
use sailfish::TemplateOnce;
use std::sync::Arc;
use ulid::Ulid;

use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use common::message::user::{UserByEmailRequest, UserByEmailResponse};
use common::service::request;

use crate::admin::autocomplete::resolve_user_names;
use crate::choice::{ChoiceCheckboxes, ChoiceList, ChoiceValue, OrreryValue, limited_heading};
use crate::component::date_row::{DateRowFields, DateRowValues};
use crate::component::event_answers::{PartOfPicked, PartOfResults, PartOfSelected};
use crate::component::facebook_questions::FacebookAnswers;
use crate::component::floating_field::{FormError, FormErrors};
use crate::component::location_picker::LocationPicker;
use crate::contact::{Contact, ContactRole, Unreachable};
use crate::event::facebook::FacebookEvent;
use crate::event::field::{EventField, EventFieldType, EventFieldValue};
use crate::event::location::{EventLocation, LocationInput, SavedAddress, answered_venue};
use crate::event::part_of::LargerEvent;
use crate::event::rules::{self, DateRow, Field as RulesField, Refusal, RowReading};
use crate::event::{EventInstance, read_instances};
use crate::project::location::{LocationMode, PlaceGiven};

use crate::middleware::authorization::Authenticated;
use crate::page_change::record_edit;
use crate::participant_file::ParticipantFile;
use crate::peering::LoadStorePeered;
use crate::project::field::{
    DIFFICULTY_VOCABULARY, ProjectField, ProjectFieldType, ProjectFieldValue,
};
use crate::project::field_source::FieldSource;
use crate::project::rules::Summary;

use super::detail_page::DetailPageKind;

mod event_editors;
pub mod publish_switch;
mod units;

pub use event_editors::EventEditors;
use units::EventUnit;
pub use units::{
    EventAdmissionDisplay, EventAttendanceDisplay, EventPartOfDisplay, EventRegistrationDisplay,
};

// ---------------------------------------------------------------------------
// Field metadata
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum FieldInputKind {
    Text,
    Textarea,
    RichText,
    Url,
    Image,
    Boolean,
    /// One of a vocabulary fixed in the code, as (stored value, human label).
    Select(&'static [(&'static str, &'static str)]),

    /// Any of the values of a list staff keep, read when the form is
    /// rendered.
    MultiCheckbox(ChoiceList),
}

#[derive(Debug, Clone)]
pub struct FieldMeta {
    pub label: &'static str,
    pub input_kind: FieldInputKind,
}

/// The difficulties a project may have, from the same vocabulary as the
/// admin's.
static DIFFICULTY_OPTIONS: LazyLock<Vec<(&'static str, &'static str)>> =
    LazyLock::new(|| vocabulary_options(DIFFICULTY_VOCABULARY));

/// The choice list a field of `kind` picks from, for a field that picks from
/// one. A choice field's label, editor, value, save and display all follow
/// from its list. Its value, as the editor reads and writes it, is the slugs of the
/// values picked, joined by ", ".
pub fn choice_field(field_type: &str, kind: DetailPageKind) -> Option<ChoiceList> {
    match (field_type, kind) {
        ("audiences", DetailPageKind::Project) => Some(ChoiceList::Audience),
        ("formats", DetailPageKind::Event) => Some(ChoiceList::EventFormat),
        ("programs", DetailPageKind::Event) => Some(ChoiceList::EventProgram),
        ("venues", DetailPageKind::Event) => Some(ChoiceList::EventVenue),
        ("topics", DetailPageKind::Event) => Some(ChoiceList::Topic),
        _ => None,
    }
}

/// The slugs of what `target` picks from `list`, as a choice field's value.
pub async fn choice_field_value(list: ChoiceList, target: &str) -> Result<String, Error> {
    Ok(ChoiceValue::of_target(list, target)
        .await?
        .into_iter()
        .collect::<Vec<_>>()
        .join(", "))
}

/// The most values a choice field of `kind` may pick from `list`, or `None`
/// for any number.
fn pick_limit(kind: DetailPageKind, list: ChoiceList) -> Option<usize> {
    match kind {
        DetailPageKind::Event => crate::event::pick_limit(list),
        DetailPageKind::Project => None,
    }
}

/// Whether `field_type` is part of where an event is held, which is edited as
/// a whole (see [`EventLocationDisplay`]), as orrery's event form edits it:
/// its parts depend on one another. The event page shows each part as it
/// shows a field, but no part is edited on its own.
pub fn edited_as_location(field_type: &str, kind: DetailPageKind) -> bool {
    kind == DetailPageKind::Event
        && (LOCATION_PARTS.contains(&field_type)
            || matches!(field_type, "entirely_online" | "venues"))
}

/// The parts of where an event is held the event page shows, in order,
/// under the mode it is held in.
const LOCATION_PARTS: &[&str] = &[
    "location_name",
    "location_description",
    "address",
    "city",
    "state",
    "zip",
    "country",
];

/// Why the values submitted for a field cannot be saved, or `None` when they
/// can.
fn refuse_values(field_type: &str, kind: DetailPageKind, values: &[String]) -> Option<String> {
    let list = choice_field(field_type, kind)?;
    match kind {
        DetailPageKind::Event => {
            crate::event::refuse_picks(list, crate::choice::distinct_picks(values))
        }
        DetailPageKind::Project => None,
    }
}

/// The field `field_type` of a `kind` of page, when it's edited on its own.
fn inline_field_meta(field_type: &str, kind: DetailPageKind) -> poem::Result<FieldMeta> {
    if edited_as_location(field_type, kind) {
        return Err(poem::Error::from_string(
            "This is changed with the rest of where the event is held.",
            poem::http::StatusCode::BAD_REQUEST,
        ));
    }
    field_meta(field_type, kind).ok_or_else(|| {
        poem::Error::from_string("Unknown field", poem::http::StatusCode::BAD_REQUEST)
    })
}

/// Why `values` can't be saved as the event `id`'s `field_type`, by the rules
/// orrery's event form keeps (see [`crate::event::rules`]), or `None` when
/// they can. A value left as it was saved isn't refused for a rule made
/// since.
async fn refuse_event_value(
    id: &str,
    field_type: &str,
    values: &[String],
) -> Result<Option<String>, Error> {
    let value = values.first().map(String::as_str).unwrap_or("");
    let stored = || read_event_field(id, field_type);
    let checked = match field_type {
        "topics" => rules::topics(
            crate::choice::distinct_picks(values),
            Some(ChoiceValue::of_target(ChoiceList::Topic, id).await?.len()),
        ),
        "name" => rules::name(value),
        "description" => rules::description(&rich_text_words(value)),
        "image" => rules::image(value, Some(&stored().await?)),
        // A virtual event keeps a way to join: its instructions, its
        // webpage or its registration link, whichever of them is changed
        // here.
        "url" => {
            let ways = WaysToJoin::of_event(id).await?;
            rules::link(value, Some(&ways.url)).and_then(|()| {
                if value.trim() == ways.url.trim() {
                    Ok(())
                } else {
                    ways.with_url(value).check()
                }
            })
        }
        "how_to_join" => {
            let ways = WaysToJoin::of_event(id).await?;
            let words = rich_text_words(value);
            if words.trim() == ways.how_to_join.trim() {
                Ok(())
            } else {
                ways.with_how_to_join(&words).check()
            }
        }
        _ => Ok(()),
    };
    Ok(checked.err().map(|refusal| refusal.message.into_owned()))
}

/// Why `values` can't be saved as the project `id`'s `field_type`, by the
/// rules orrery's project forms keep (see [`crate::project::rules`]), or
/// `None` when they can.
async fn refuse_project_value(
    id: &str,
    field_type: &str,
    values: &[String],
) -> Result<Option<String>, Error> {
    let Some(summary) = Summary::of_field(field_type) else {
        return Ok(None);
    };
    let value = values.first().map(String::as_str).unwrap_or("");
    let stored = read_project_field(id, field_type).await?;
    Ok(summary.problem(value, Some(&stored)))
}

/// The words of rich text as the editor submits it (Quill Delta, or older
/// HTML or Markdown), without its markup.
fn rich_text_words(value: &str) -> String {
    common::quill::to_delta(value, None)
        .map(|delta| common::quill::delta_to_excerpt(&delta, 80))
        .unwrap_or_else(|_| value.to_string())
}

/// Where the event `id` is held, as orrery's event form asks it.
async fn event_mode(id: &str) -> Result<Option<LocationMode>, Error> {
    let row = sqlx::query!(
        r#"SELECT location_type, entirely_online AS "entirely_online: bool"
           FROM events WHERE event_id = ?"#,
        id
    )
    .fetch_one(db())
    .await?;
    Ok(LocationMode::of_event(
        &row.location_type,
        row.entirely_online,
    ))
}

/// Where an event is held, and the ways people can learn how to join it,
/// which a virtual event must keep one of ([`rules::way_to_join`]): changing
/// any of them on the event page is checked against the others as saved.
#[derive(Debug, Clone)]
struct WaysToJoin {
    /// `None` for a saved `location_type` that names no mode.
    mode: Option<LocationMode>,
    /// The words of the instructions, without their markup.
    how_to_join: String,
    url: String,
    ticket_url: String,
}

impl WaysToJoin {
    /// The event `id`'s, as saved.
    async fn of_event(id: &str) -> Result<Self, Error> {
        let row = sqlx::query!(
            r#"SELECT location_type, entirely_online AS "entirely_online: bool",
                      how_to_join, url, ticket_url
               FROM events WHERE event_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?;
        Ok(WaysToJoin {
            mode: LocationMode::of_event(&row.location_type, row.entirely_online),
            how_to_join: rich_text_words(&row.how_to_join),
            url: row.url,
            ticket_url: row.ticket_url,
        })
    }

    fn with_mode(self, mode: LocationMode) -> Self {
        WaysToJoin {
            mode: Some(mode),
            ..self
        }
    }

    fn with_how_to_join(self, words: &str) -> Self {
        WaysToJoin {
            how_to_join: words.to_string(),
            ..self
        }
    }

    fn with_url(self, url: &str) -> Self {
        WaysToJoin {
            url: url.to_string(),
            ..self
        }
    }

    fn with_ticket_url(self, ticket_url: &str) -> Self {
        WaysToJoin {
            ticket_url: ticket_url.to_string(),
            ..self
        }
    }

    /// Whether these leave the event a way to join, if it needs one.
    fn check(&self) -> rules::Checked {
        self.mode.map_or(Ok(()), |mode| {
            rules::way_to_join(mode, &self.how_to_join, &self.url, &self.ticket_url)
        })
    }
}

/// Options whose values are their own labels.
fn vocabulary_options(vocabulary: &[&'static str]) -> Vec<(&'static str, &'static str)> {
    vocabulary.iter().map(|value| (*value, *value)).collect()
}

/// Map field_type string to its metadata. Returns None for unknown fields.
pub fn field_meta(field_type: &str, kind: DetailPageKind) -> Option<FieldMeta> {
    if let Some(list) = choice_field(field_type, kind) {
        return Some(FieldMeta {
            label: match kind {
                DetailPageKind::Event => crate::event::choice_question(list),
                DetailPageKind::Project => list.heading(),
            },
            input_kind: FieldInputKind::MultiCheckbox(list),
        });
    }

    match (field_type, kind) {
        // An event's fields, in the words orrery's event form settled on.
        ("name", DetailPageKind::Event) => Some(FieldMeta {
            label: "Event name",
            input_kind: FieldInputKind::Text,
        }),
        ("presenter", DetailPageKind::Event) => Some(FieldMeta {
            label: crate::event::PRESENTER_LABEL,
            input_kind: FieldInputKind::Text,
        }),
        ("image", DetailPageKind::Event) => Some(FieldMeta {
            label: "Image link",
            input_kind: FieldInputKind::Image,
        }),
        ("image_credit", DetailPageKind::Event) => Some(FieldMeta {
            label: "Image source and credit",
            input_kind: FieldInputKind::Text,
        }),
        ("url", DetailPageKind::Event) => Some(FieldMeta {
            label: "Event webpage",
            input_kind: FieldInputKind::Url,
        }),
        ("description", DetailPageKind::Event) => Some(FieldMeta {
            label: "Event description",
            input_kind: FieldInputKind::RichText,
        }),
        ("how_to_join", DetailPageKind::Event) => Some(FieldMeta {
            label: "How to participate",
            input_kind: FieldInputKind::RichText,
        }),
        ("location_name", DetailPageKind::Event) => Some(FieldMeta {
            label: "Venue name",
            input_kind: FieldInputKind::Text,
        }),
        ("location_description", DetailPageKind::Event) => Some(FieldMeta {
            label: "Location note",
            input_kind: FieldInputKind::Textarea,
        }),
        ("address", DetailPageKind::Event) => Some(FieldMeta {
            label: "Street address",
            input_kind: FieldInputKind::Text,
        }),
        ("state", DetailPageKind::Event) => Some(FieldMeta {
            label: "State / Province",
            input_kind: FieldInputKind::Text,
        }),
        ("zip", DetailPageKind::Event) => Some(FieldMeta {
            label: "ZIP / Postal code",
            input_kind: FieldInputKind::Text,
        }),
        ("entirely_online", DetailPageKind::Event) => Some(FieldMeta {
            label: "How will people attend?",
            input_kind: FieldInputKind::Boolean,
        }),

        // Common fields (both projects and events)
        ("name", _) => Some(FieldMeta {
            label: "Name",
            input_kind: FieldInputKind::Text,
        }),
        ("presenter", _) => Some(FieldMeta {
            label: "Presenter",
            input_kind: FieldInputKind::Text,
        }),
        ("image", _) => Some(FieldMeta {
            label: "Image",
            input_kind: FieldInputKind::Image,
        }),
        ("image_credit", _) => Some(FieldMeta {
            label: "Image Credit",
            input_kind: FieldInputKind::Text,
        }),
        ("url", _) => Some(FieldMeta {
            label: "URL",
            input_kind: FieldInputKind::Url,
        }),
        ("description", _) => Some(FieldMeta {
            label: "Description",
            input_kind: FieldInputKind::RichText,
        }),
        ("how_to_join", _) => Some(FieldMeta {
            label: "How to Get Started",
            input_kind: FieldInputKind::RichText,
        }),
        ("location_name", _) => Some(FieldMeta {
            label: "Location Name",
            input_kind: FieldInputKind::Text,
        }),
        ("location_description", _) => Some(FieldMeta {
            label: "Location Description",
            input_kind: FieldInputKind::Textarea,
        }),
        ("address", _) => Some(FieldMeta {
            label: "Address",
            input_kind: FieldInputKind::Text,
        }),
        ("city", _) => Some(FieldMeta {
            label: "City",
            input_kind: FieldInputKind::Text,
        }),
        ("state", _) => Some(FieldMeta {
            label: "State",
            input_kind: FieldInputKind::Text,
        }),
        ("zip", _) => Some(FieldMeta {
            label: "Zip",
            input_kind: FieldInputKind::Text,
        }),
        ("country", _) => Some(FieldMeta {
            label: "Country",
            input_kind: FieldInputKind::Text,
        }),
        ("entirely_online", _) => Some(FieldMeta {
            label: "Entirely Online",
            input_kind: FieldInputKind::Boolean,
        }),

        // Project-only displayed fields
        ("goal", DetailPageKind::Project) => Some(FieldMeta {
            label: "Goal",
            input_kind: FieldInputKind::Textarea,
        }),
        ("task", DetailPageKind::Project) => Some(FieldMeta {
            label: "Task",
            input_kind: FieldInputKind::Textarea,
        }),
        ("video_url", DetailPageKind::Project) => Some(FieldMeta {
            label: "How-To Video",
            input_kind: FieldInputKind::Url,
        }),
        ("video_label", DetailPageKind::Project) => Some(FieldMeta {
            label: "How-To Video Label",
            input_kind: FieldInputKind::Text,
        }),
        ("total_expense", DetailPageKind::Project) => Some(FieldMeta {
            label: "Total Expense",
            input_kind: FieldInputKind::Text,
        }),
        ("time_per_participation", DetailPageKind::Project) => Some(FieldMeta {
            label: "Time Per Participation",
            input_kind: FieldInputKind::Text,
        }),
        ("participation_schedule", DetailPageKind::Project) => Some(FieldMeta {
            label: "Participation Schedule",
            input_kind: FieldInputKind::Text,
        }),
        ("mobile_app_url", DetailPageKind::Project) => Some(FieldMeta {
            label: "Mobile App URL",
            input_kind: FieldInputKind::Url,
        }),
        ("mobile_app_url_ios", DetailPageKind::Project) => Some(FieldMeta {
            label: "iOS App URL",
            input_kind: FieldInputKind::Url,
        }),
        ("mobile_app_url_android", DetailPageKind::Project) => Some(FieldMeta {
            label: "Android App URL",
            input_kind: FieldInputKind::Url,
        }),
        ("training_materials", DetailPageKind::Project) => Some(FieldMeta {
            label: "Training Materials URL",
            input_kind: FieldInputKind::Url,
        }),
        ("classroom_materials", DetailPageKind::Project) => Some(FieldMeta {
            label: "Classroom Materials URL",
            input_kind: FieldInputKind::Url,
        }),
        ("twitter_name", DetailPageKind::Project) => Some(FieldMeta {
            label: "Twitter/X Handle",
            input_kind: FieldInputKind::Text,
        }),
        ("facebook_page", DetailPageKind::Project) => Some(FieldMeta {
            label: "Facebook Page",
            input_kind: FieldInputKind::Text,
        }),
        ("instagram_page", DetailPageKind::Project) => Some(FieldMeta {
            label: "Instagram Page",
            input_kind: FieldInputKind::Text,
        }),
        ("tags", _) => Some(FieldMeta {
            label: "Tags",
            input_kind: FieldInputKind::Text,
        }),

        // Project additional fields
        ("status", DetailPageKind::Project) => Some(FieldMeta {
            label: "Status",
            input_kind: FieldInputKind::Select(&[
                ("Active", "Active"),
                ("PeriodicallyActive", "Periodically Active"),
                ("Complete", "Complete"),
                ("Hiatus", "Hiatus"),
                ("Pending", "Pending"),
                ("Hidden", "Hidden"),
            ]),
        }),
        ("difficulty", DetailPageKind::Project) => Some(FieldMeta {
            label: "Difficulty",
            input_kind: FieldInputKind::Select(&DIFFICULTY_OPTIONS),
        }),
        ("search_terms", DetailPageKind::Project) => Some(FieldMeta {
            label: "Search Terms",
            input_kind: FieldInputKind::Textarea,
        }),
        ("signup_url", DetailPageKind::Project) => Some(FieldMeta {
            label: "Signup URL",
            input_kind: FieldInputKind::Url,
        }),
        ("opengraph_description", DetailPageKind::Project) => Some(FieldMeta {
            label: "OpenGraph Description",
            input_kind: FieldInputKind::Textarea,
        }),
        ("begin", DetailPageKind::Project) => Some(FieldMeta {
            label: "Begin Date",
            input_kind: FieldInputKind::Text,
        }),
        ("end", DetailPageKind::Project) => Some(FieldMeta {
            label: "End Date",
            input_kind: FieldInputKind::Text,
        }),
        ("project_timing", DetailPageKind::Project) => Some(FieldMeta {
            label: "Project Timing",
            input_kind: FieldInputKind::Text,
        }),
        ("year_started", DetailPageKind::Project) => Some(FieldMeta {
            label: "Year Started",
            input_kind: FieldInputKind::Text,
        }),
        ("on_demand", DetailPageKind::Project) => Some(FieldMeta {
            label: "On Demand",
            input_kind: FieldInputKind::Boolean,
        }),
        ("in_person", DetailPageKind::Project) => Some(FieldMeta {
            label: "In Person",
            input_kind: FieldInputKind::Boolean,
        }),
        ("indoors", DetailPageKind::Project) => Some(FieldMeta {
            label: "Indoors",
            input_kind: FieldInputKind::Boolean,
        }),
        ("outdoors", DetailPageKind::Project) => Some(FieldMeta {
            label: "Outdoors",
            input_kind: FieldInputKind::Boolean,
        }),
        ("regions_description", DetailPageKind::Project) => Some(FieldMeta {
            label: "Name of the geographic area",
            input_kind: FieldInputKind::Textarea,
        }),
        ("materials", DetailPageKind::Project) => Some(FieldMeta {
            label: "Materials",
            input_kind: FieldInputKind::Textarea,
        }),
        ("gear", DetailPageKind::Project) => Some(FieldMeta {
            label: "Gear",
            input_kind: FieldInputKind::Textarea,
        }),
        ("outcomes_label", DetailPageKind::Project) => Some(FieldMeta {
            label: "Outcomes Label",
            input_kind: FieldInputKind::Text,
        }),
        ("outcomes_link", DetailPageKind::Project) => Some(FieldMeta {
            label: "Outcomes Link",
            input_kind: FieldInputKind::Url,
        }),
        ("time_required", DetailPageKind::Project) => Some(FieldMeta {
            label: "Time Required",
            input_kind: FieldInputKind::Text,
        }),
        ("consent_statement", DetailPageKind::Project) => Some(FieldMeta {
            label: "Consent Statement",
            input_kind: FieldInputKind::Textarea,
        }),
        ("data_publication_url", DetailPageKind::Project) => Some(FieldMeta {
            label: "Data Publication URL",
            input_kind: FieldInputKind::Url,
        }),
        ("data_license", DetailPageKind::Project) => Some(FieldMeta {
            label: "Data License",
            input_kind: FieldInputKind::Text,
        }),
        ("university_affiliation", DetailPageKind::Project) => Some(FieldMeta {
            label: "University Affiliation",
            input_kind: FieldInputKind::Text,
        }),
        ("participation_degree", DetailPageKind::Project) => Some(FieldMeta {
            label: "Participation Degree",
            input_kind: FieldInputKind::Select(&[
                ("CoCreated", "Co-Created"),
                ("Collaborative", "Collaborative"),
                ("Contributory", "Contributory"),
                ("Contractual", "Contractual"),
            ]),
        }),

        // Event additional fields
        ("status", DetailPageKind::Event) => Some(FieldMeta {
            label: "Status",
            input_kind: FieldInputKind::Select(&[("Active", "Active"), ("Cancelled", "Cancelled")]),
        }),

        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Permission helper
// ---------------------------------------------------------------------------

/// Check whether the user can edit the given project/event, by the rule
/// every edit follows ([`crate::edit_access`]).
/// Returns (can_edit, is_staff_editor).
pub async fn check_edit_permission(
    target_id: &str,
    user: &BasicInfo,
    kind: DetailPageKind,
) -> Result<(bool, bool), Error> {
    use crate::edit_access::{Editor, may_edit};

    let editor = Editor::from(user);

    let Ok(target) = Ulid::from_string(target_id) else {
        return Ok((false, editor.is_staff));
    };

    Ok((may_edit(kind.page(target), editor).await?, editor.is_staff))
}

/// Determine the kind (Project vs Event) for a target_id by checking which table it exists in.
async fn resolve_kind(target_id: &str) -> Result<DetailPageKind, Error> {
    let is_project = sqlx::query_scalar!(
        r#"SELECT 1 as "v!: i32" FROM projects WHERE project_id = ?"#,
        target_id
    )
    .fetch_optional(db())
    .await?
    .is_some();

    if is_project {
        Ok(DetailPageKind::Project)
    } else {
        Ok(DetailPageKind::Event)
    }
}

// ---------------------------------------------------------------------------
// Read current field value from database
// ---------------------------------------------------------------------------

async fn read_field_value(
    target_id: &str,
    field_type: &str,
    kind: DetailPageKind,
) -> Result<String, Error> {
    if let Some(list) = choice_field(field_type, kind) {
        return choice_field_value(list, target_id).await;
    }

    match kind {
        DetailPageKind::Project => read_project_field(target_id, field_type).await,
        DetailPageKind::Event => read_event_field(target_id, field_type).await,
    }
}

async fn read_project_field(id: &str, field_type: &str) -> Result<String, Error> {
    match field_type {
        "name" => Ok(
            sqlx::query_scalar!("SELECT name FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "presenter" => Ok(sqlx::query_scalar!(
            "SELECT presenter FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "image" => Ok(
            sqlx::query_scalar!("SELECT image FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "image_credit" => Ok(sqlx::query_scalar!(
            "SELECT image_credit FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "url" => Ok(
            sqlx::query_scalar!("SELECT url FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "goal" => Ok(
            sqlx::query_scalar!("SELECT goal FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "task" => Ok(
            sqlx::query_scalar!("SELECT task FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "description" => Ok(sqlx::query_scalar!(
            "SELECT description FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "how_to_join" => Ok(sqlx::query_scalar!(
            "SELECT how_to_join FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "location_name" => Ok(sqlx::query_scalar!(
            "SELECT location_name FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "location_description" => Ok(sqlx::query_scalar!(
            "SELECT location_description FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "address" => Ok(sqlx::query_scalar!(
            "SELECT address FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "city" => Ok(
            sqlx::query_scalar!("SELECT city FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "state" => Ok(
            sqlx::query_scalar!("SELECT state FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "zip" => Ok(
            sqlx::query_scalar!("SELECT zip FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "country" => Ok(sqlx::query_scalar!(
            "SELECT country FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "entirely_online" => {
            let v = sqlx::query_scalar!(
                r#"SELECT entirely_online as "v: bool" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(if v { "true" } else { "false" }.to_string())
        }
        "video_url" => Ok(sqlx::query_scalar!(
            "SELECT video_url FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "video_label" => Ok(sqlx::query_scalar!(
            "SELECT video_label FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "total_expense" => {
            let v = sqlx::query_scalar!(
                "SELECT total_expense FROM projects WHERE project_id = ?",
                id
            )
            .fetch_one(db())
            .await?;
            Ok(v.map(|f| f.to_string()).unwrap_or_default())
        }
        "time_per_participation" => Ok(sqlx::query_scalar!(
            "SELECT time_per_participation FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "participation_schedule" => Ok(sqlx::query_scalar!(
            "SELECT participation_schedule FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "mobile_app_url" => Ok(sqlx::query_scalar!(
            "SELECT mobile_app_url FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "mobile_app_url_ios" => Ok(sqlx::query_scalar!(
            "SELECT mobile_app_url_ios FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "mobile_app_url_android" => Ok(sqlx::query_scalar!(
            "SELECT mobile_app_url_android FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "training_materials" => Ok(sqlx::query_scalar!(
            "SELECT training_materials FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "classroom_materials" => Ok(sqlx::query_scalar!(
            "SELECT classroom_materials FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "twitter_name" => Ok(sqlx::query_scalar!(
            "SELECT twitter_name FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "facebook_page" => Ok(sqlx::query_scalar!(
            "SELECT facebook_page FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "instagram_page" => Ok(sqlx::query_scalar!(
            "SELECT instagram_page FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "tags" => {
            let tags: Vec<String> = sqlx::query_scalar!(
                "SELECT tag FROM project_tags WHERE project_id = ? ORDER BY tag",
                id
            )
            .fetch_all(db())
            .await?;
            Ok(tags.join(", "))
        }
        // Additional fields
        "status" => Ok(sqlx::query_scalar!(
            r#"SELECT status as "s: String" FROM projects WHERE project_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?),
        "difficulty" => Ok(sqlx::query_scalar!(
            "SELECT difficulty FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "search_terms" => Ok(sqlx::query_scalar!(
            "SELECT search_terms FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "signup_url" => Ok(sqlx::query_scalar!(
            "SELECT signup_url FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "opengraph_description" => Ok(sqlx::query_scalar!(
            "SELECT opengraph_description FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "begin" => {
            let v = sqlx::query_scalar!(
                r#"SELECT begin as "v: String" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(v.unwrap_or_default())
        }
        "end" => {
            let v = sqlx::query_scalar!(
                r#"SELECT "end" as "v: String" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(v.unwrap_or_default())
        }
        "project_timing" => Ok(sqlx::query_scalar!(
            "SELECT project_timing FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "year_started" => {
            let v =
                sqlx::query_scalar!("SELECT year_started FROM projects WHERE project_id = ?", id)
                    .fetch_one(db())
                    .await?;
            Ok(v.map(|y| y.to_string()).unwrap_or_default())
        }
        "on_demand" => {
            let v = sqlx::query_scalar!(
                r#"SELECT on_demand as "v: bool" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(if v { "true" } else { "false" }.to_string())
        }
        "in_person" => {
            let v = sqlx::query_scalar!(
                r#"SELECT in_person as "v: bool" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(if v { "true" } else { "false" }.to_string())
        }
        "indoors" => {
            let v = sqlx::query_scalar!(
                r#"SELECT indoors as "v: bool" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(if v { "true" } else { "false" }.to_string())
        }
        "outdoors" => {
            let v = sqlx::query_scalar!(
                r#"SELECT outdoors as "v: bool" FROM projects WHERE project_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(if v { "true" } else { "false" }.to_string())
        }
        "regions_description" => Ok(sqlx::query_scalar!(
            "SELECT regions_description FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "materials" => Ok(sqlx::query_scalar!(
            "SELECT materials FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "gear" => Ok(
            sqlx::query_scalar!("SELECT gear FROM projects WHERE project_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "outcomes_label" => Ok(sqlx::query_scalar!(
            "SELECT outcomes_label FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "outcomes_link" => Ok(sqlx::query_scalar!(
            "SELECT outcomes_link FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "time_required" => Ok(sqlx::query_scalar!(
            "SELECT time_required FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "consent_statement" => Ok(sqlx::query_scalar!(
            "SELECT consent_statement FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "data_publication_url" => Ok(sqlx::query_scalar!(
            "SELECT data_publication_url FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "data_license" => Ok(sqlx::query_scalar!(
            "SELECT data_license FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "university_affiliation" => Ok(sqlx::query_scalar!(
            "SELECT university_affiliation FROM projects WHERE project_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "participation_degree" => Ok(sqlx::query_scalar!(
            r#"SELECT participation_degree as "v: String" FROM projects WHERE project_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?),
        _ => Err(anyhow::anyhow!("Unknown project field: {}", field_type)),
    }
}

async fn read_event_field(id: &str, field_type: &str) -> Result<String, Error> {
    match field_type {
        "tags" => {
            let mut tags: Vec<String> = crate::event::read_tags(db(), id)
                .await?
                .into_iter()
                .map(|tag| tag.to_string())
                .collect();
            tags.sort();
            Ok(tags.join(", "))
        }
        "name" => Ok(
            sqlx::query_scalar!("SELECT name FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "presenter" => Ok(sqlx::query_scalar!(
            "SELECT presenter FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "image" => Ok(
            sqlx::query_scalar!("SELECT image FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "image_credit" => Ok(sqlx::query_scalar!(
            "SELECT image_credit FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "url" => Ok(
            sqlx::query_scalar!("SELECT url FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "description" => Ok(sqlx::query_scalar!(
            "SELECT description FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "how_to_join" => Ok(sqlx::query_scalar!(
            "SELECT how_to_join FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "location_name" => Ok(sqlx::query_scalar!(
            "SELECT location_name FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "location_description" => Ok(sqlx::query_scalar!(
            "SELECT location_description FROM events WHERE event_id = ?",
            id
        )
        .fetch_one(db())
        .await?),
        "address" => Ok(
            sqlx::query_scalar!("SELECT address FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "city" => Ok(
            sqlx::query_scalar!("SELECT city FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "state" => Ok(
            sqlx::query_scalar!("SELECT state FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "zip" => Ok(
            sqlx::query_scalar!("SELECT zip FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "country" => Ok(
            sqlx::query_scalar!("SELECT country FROM events WHERE event_id = ?", id)
                .fetch_one(db())
                .await?,
        ),
        "entirely_online" => {
            let v = sqlx::query_scalar!(
                r#"SELECT entirely_online as "v: bool" FROM events WHERE event_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?;
            Ok(if v { "true" } else { "false" }.to_string())
        }
        "status" => Ok(sqlx::query_scalar!(
            r#"SELECT status as "v: String" FROM events WHERE event_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?),
        _ => Err(anyhow::anyhow!("Unknown event field: {}", field_type)),
    }
}

// ---------------------------------------------------------------------------
// Parse form value into field value and store
// ---------------------------------------------------------------------------

use common::insensitivestring::InsensitiveString;
use std::collections::HashSet;

async fn save_project_field(
    project_id: Ulid,
    field_type: &str,
    values: &[String],
    source: FieldSource,
) -> Result<(), Error> {
    let value = values.first().map(|s| s.as_str()).unwrap_or("");
    let field_value = match field_type {
        "name" => ProjectFieldValue::Name(value.to_string()),
        "presenter" => ProjectFieldValue::Presenter(value.to_string()),
        "image" => ProjectFieldValue::Image(value.to_string()),
        "image_credit" => ProjectFieldValue::ImageCredit(value.to_string()),
        "url" => ProjectFieldValue::Url(value.to_string()),
        "goal" => ProjectFieldValue::Goal(value.to_string()),
        "task" => ProjectFieldValue::Task(value.to_string()),
        "description" => ProjectFieldValue::Description(value.to_string()),
        "how_to_join" => ProjectFieldValue::HowToJoin(value.to_string()),
        "location_name" => ProjectFieldValue::LocationName(value.to_string()),
        "location_description" => ProjectFieldValue::LocationDescription(value.to_string()),
        "address" => ProjectFieldValue::Address(value.to_string()),
        "city" => ProjectFieldValue::City(value.to_string()),
        "state" => ProjectFieldValue::State(value.to_string()),
        "zip" => ProjectFieldValue::Zip(value.to_string()),
        "country" => ProjectFieldValue::Country(value.to_string()),
        "entirely_online" => ProjectFieldValue::EntirelyOnline(value == "true"),
        "video_url" => ProjectFieldValue::VideoUrl(value.to_string()),
        "video_label" => ProjectFieldValue::VideoLabel(value.to_string()),
        "total_expense" => {
            let v = if value.is_empty() {
                None
            } else {
                value.parse::<f32>().ok()
            };
            ProjectFieldValue::TotalExpense(v)
        }
        "time_per_participation" => ProjectFieldValue::TimePerParticipation(value.to_string()),
        "participation_schedule" => ProjectFieldValue::ParticipationSchedule(value.to_string()),
        "mobile_app_url" => ProjectFieldValue::MobileAppUrl(value.to_string()),
        "mobile_app_url_ios" => ProjectFieldValue::MobileAppUrlIos(value.to_string()),
        "mobile_app_url_android" => ProjectFieldValue::MobileAppUrlAndroid(value.to_string()),
        "training_materials" => ProjectFieldValue::TrainingMaterials(value.to_string()),
        "classroom_materials" => ProjectFieldValue::ClassroomMaterials(value.to_string()),
        "twitter_name" => ProjectFieldValue::TwitterName(value.to_string()),
        "facebook_page" => ProjectFieldValue::FacebookPage(value.to_string()),
        "instagram_page" => ProjectFieldValue::InstagramPage(value.to_string()),
        "tags" => {
            let tags: HashSet<InsensitiveString> = value
                .split(',')
                .map(|s| InsensitiveString::from(s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect();
            ProjectFieldValue::Tags(tags)
        }
        "audiences" => ProjectFieldValue::Audience(
            ChoiceValue::known_for(
                ChoiceList::Audience,
                &project_id.to_string(),
                values.iter().cloned(),
            )
            .await?,
        ),
        // Additional fields
        "status" => {
            let status = match value {
                "Active" => crate::project::ProjectStatus::Active,
                "PeriodicallyActive" => crate::project::ProjectStatus::PeriodicallyActive,
                "Complete" => crate::project::ProjectStatus::Complete,
                "Hiatus" => crate::project::ProjectStatus::Hiatus,
                "Pending" => crate::project::ProjectStatus::Pending,
                "Hidden" => crate::project::ProjectStatus::Hidden,
                "Expired" => crate::project::ProjectStatus::Expired,
                _ => return Err(anyhow::anyhow!("Invalid status: {}", value)),
            };
            ProjectFieldValue::Status(status)
        }
        "difficulty" => ProjectFieldValue::Difficulty(value.to_string()),
        "search_terms" => ProjectFieldValue::SearchTerms(value.to_string()),
        "signup_url" => ProjectFieldValue::SignupUrl(value.to_string()),
        "opengraph_description" => ProjectFieldValue::OpengraphDescription(value.to_string()),
        "begin" => {
            let ts = if value.is_empty() {
                None
            } else {
                Some(TimeString::try_from(value.to_string())?)
            };
            ProjectFieldValue::Begin(ts)
        }
        "end" => {
            let ts = if value.is_empty() {
                None
            } else {
                Some(TimeString::try_from(value.to_string())?)
            };
            ProjectFieldValue::End(ts)
        }
        "project_timing" => ProjectFieldValue::ProjectTiming(value.to_string()),
        "year_started" => {
            let v = if value.is_empty() {
                None
            } else {
                Some(value.parse::<i32>()?)
            };
            ProjectFieldValue::YearStarted(v)
        }
        "on_demand" => ProjectFieldValue::OnDemand(value == "true"),
        "in_person" => ProjectFieldValue::InPerson(value == "true"),
        "indoors" => ProjectFieldValue::Indoors(value == "true"),
        "outdoors" => ProjectFieldValue::Outdoors(value == "true"),
        "regions_description" => ProjectFieldValue::RegionsDescription(value.to_string()),
        "materials" => ProjectFieldValue::Materials(value.to_string()),
        "gear" => ProjectFieldValue::Gear(value.to_string()),
        "outcomes_label" => ProjectFieldValue::OutcomesLabel(value.to_string()),
        "outcomes_link" => ProjectFieldValue::OutcomesLink(value.to_string()),
        "time_required" => ProjectFieldValue::TimeRequired(value.to_string()),
        "consent_statement" => ProjectFieldValue::ConsentStatement(value.to_string()),
        "data_publication_url" => ProjectFieldValue::DataPublicationUrl(value.to_string()),
        "data_license" => ProjectFieldValue::DataLicense(value.to_string()),
        "university_affiliation" => ProjectFieldValue::UniversityAffiliation(value.to_string()),
        "participation_degree" => {
            let pd = match value {
                "CoCreated" => crate::project::ProjectParticipationDegree::CoCreated,
                "Collaborative" => crate::project::ProjectParticipationDegree::Collaborative,
                "Contributory" => crate::project::ProjectParticipationDegree::Contributory,
                "Contractual" => crate::project::ProjectParticipationDegree::Contractual,
                "Collegial" => crate::project::ProjectParticipationDegree::Collegial,
                _ => return Err(anyhow::anyhow!("Invalid participation degree: {}", value)),
            };
            ProjectFieldValue::ParticipationDegree(pd)
        }
        _ => return Err(anyhow::anyhow!("Unknown project field: {}", field_type)),
    };

    let moves_point = field_value.is_address_part();
    let field = ProjectField::with_source(project_id, field_value, source);
    field.store().await?;
    if moves_point {
        crate::geocode::repin_project(project_id, Some(source)).await?;
    }
    Ok(())
}

async fn save_event_field(
    event_id: Ulid,
    field_type: &str,
    values: &[String],
) -> Result<(), Error> {
    let value = values.first().map(|s| s.as_str()).unwrap_or("");
    let field_value = if let Some(list) = choice_field(field_type, DetailPageKind::Event) {
        let mut slugs =
            ChoiceValue::known_for(list, &event_id.to_string(), values.iter().cloned()).await?;
        // Online comes from where the event is held alone.
        if let Some(online) = OrreryValue::EVENT_ONLINE.find().await?
            && online.list == list
        {
            let online_now = event_mode(&event_id.to_string()).await? == Some(LocationMode::Online);
            crate::event::location::settle_online(&mut slugs, &online, online_now);
        }
        EventFieldValue::choices(list, slugs)
            .ok_or_else(|| anyhow::anyhow!("Events pick nothing from {list:?}"))?
    } else {
        match field_type {
            "name" => EventFieldValue::Name(value.to_string()),
            "tags" => EventFieldValue::Tags(
                crate::tag::split(value)
                    .map(common::insensitivestring::InsensitiveString::from)
                    .collect(),
            ),
            "presenter" => EventFieldValue::Presenter(value.to_string()),
            "image" => EventFieldValue::Image(value.to_string()),
            "image_credit" => EventFieldValue::ImageCredit(value.to_string()),
            "url" => EventFieldValue::Url(value.to_string()),
            "description" => EventFieldValue::Description(value.to_string()),
            "how_to_join" => EventFieldValue::HowToJoin(value.to_string()),
            "location_name" => EventFieldValue::LocationName(value.to_string()),
            "location_description" => EventFieldValue::LocationDescription(value.to_string()),
            "address" => EventFieldValue::Address(value.to_string()),
            "city" => EventFieldValue::City(value.to_string()),
            "state" => EventFieldValue::State(value.to_string()),
            "zip" => EventFieldValue::Zip(value.to_string()),
            "country" => EventFieldValue::Country(value.to_string()),
            "entirely_online" => EventFieldValue::EntirelyOnline(value == "true"),
            "status" => {
                let status = match value {
                    "Active" => crate::event::EventStatus::Active,
                    "Cancelled" => crate::event::EventStatus::Cancelled,
                    "Expired" => crate::event::EventStatus::Expired,
                    _ => return Err(anyhow::anyhow!("Invalid event status: {}", value)),
                };
                EventFieldValue::Status(status)
            }
            _ => return Err(anyhow::anyhow!("Unknown event field: {}", field_type)),
        }
    };

    let moves_point = field_value.is_address_part();
    let field = EventField::new(event_id, field_value);
    field.store().await?;
    if moves_point {
        crate::geocode::repin_event(event_id).await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Templates
// ---------------------------------------------------------------------------

/// An optional extra field shown alongside the main field in the edit form.
#[derive(Debug, Clone)]
pub struct SupplementalField {
    pub name: String,
    pub label: String,
    pub input_kind: FieldInputKind,
    pub current_value: String,
    pub placeholder: String,
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_field_edit.stpl.html")]
struct FieldEditForm {
    target_id: String,
    field_type: String,
    label: String,
    input_kind: FieldInputKind,

    /// The boxes a `MultiCheckbox` offers, read from its list.
    checkboxes: Option<ChoiceCheckboxes>,

    current_value: String,
    supplemental: Option<SupplementalField>,

    /// Why the values last submitted were not saved.
    refusal: Option<String>,
}

impl FieldEditForm {
    /// The form for editing `field_type` of the `kind` of page `target_id`
    /// is, holding `current_value`.
    async fn new(
        target_id: String,
        field_type: String,
        kind: DetailPageKind,
        meta: FieldMeta,
        current_value: String,
        supplemental: Option<SupplementalField>,
        refusal: Option<String>,
    ) -> Result<Self, Error> {
        let (label, checkboxes) = match meta.input_kind {
            FieldInputKind::MultiCheckbox(list) => {
                let limit = pick_limit(kind, list);
                let picked = current_value
                    .split(',')
                    .map(str::trim)
                    .filter(|slug| !slug.is_empty())
                    .map(str::to_string)
                    .collect();
                // Offered as to the page as it's saved, which a refused
                // change hasn't touched.
                let kept = ChoiceValue::of_target(list, &target_id).await?;
                let (heading, values) = match kind {
                    // As the event forms offer them.
                    DetailPageKind::Event => (
                        crate::event::choice_legend(list),
                        crate::event::offered(list, &kept).await?,
                    ),
                    DetailPageKind::Project => (
                        limited_heading(meta.label, limit),
                        ChoiceValue::offered(list, &kept).await?,
                    ),
                };
                (
                    heading,
                    Some(
                        ChoiceCheckboxes::new("value", values, picked, limit).stacked(
                            kind == DetailPageKind::Event && crate::event::choice_stacked(list),
                        ),
                    ),
                )
            }
            _ => (meta.label.into(), None),
        };

        Ok(FieldEditForm {
            target_id,
            field_type,
            label: label.into_owned(),
            input_kind: meta.input_kind,
            checkboxes,
            current_value,
            supplemental,
            refusal,
        })
    }
}

#[derive(TemplateOnce, Clone)]
#[template(path = "pages/detail_page_field_display.stpl.html")]
pub struct FieldDisplay {
    pub target_id: String,
    pub field_type: String,
    pub label: String,
    pub can_edit: bool,
    pub content_html: String,
    pub empty: bool,
    /// Extra classes on the `#field-X` wrapper beyond `relative` (e.g. inline layout).
    pub wrapper_extra: &'static str,
    /// Whether the edit button flows inline (for inline/icon fields) rather than
    /// being absolutely positioned in the corner.
    pub inline_button: bool,
    /// Whether to show the field label in editing mode. False for fields whose
    /// rendered content already includes a heading (ribbon boxes, the online
    /// toggle) or that are icon-only adornments.
    pub show_label: bool,
    /// Whether the display replaces the one on the page out of band, beside a
    /// response to a change that changed this field too.
    pub oob: bool,
}

impl FieldDisplay {
    pub fn build(
        target_id: String,
        field_type: &str,
        kind: DetailPageKind,
        label: String,
        can_edit: bool,
        content_html: String,
        empty: bool,
    ) -> Self {
        FieldDisplay {
            wrapper_extra: field_wrapper_extra(field_type, kind),
            inline_button: field_inline_button(field_type),
            show_label: !field_self_labeled(field_type, kind),
            target_id,
            field_type: field_type.to_string(),
            label,
            can_edit,
            content_html,
            empty,
            oob: false,
        }
    }

    /// Replace the field's display on the page out of band.
    pub fn out_of_band(mut self) -> Self {
        self.oob = true;
        self
    }
}

/// Fields whose rendered content already carries its own heading (ribbon
/// boxes / the online toggle), that sit in a box the page heads with their
/// name, or that are icon-only links — for these the wrapper should not add a
/// separate label.
fn field_self_labeled(field_type: &str, kind: DetailPageKind) -> bool {
    choice_field(field_type, kind).is_some()
        || matches!(
            field_type,
            "goal"
                | "task"
                | "description"
                | "how_to_join"
                | "video_url"
                | "total_expense"
                | "time_per_participation"
                | "participation_schedule"
                | "training_materials"
                | "classroom_materials"
                | "entirely_online"
                | "mobile_app_url"
                | "mobile_app_url_ios"
                | "mobile_app_url_android"
                | "facebook_page"
                | "twitter_name"
                | "instagram_page"
        )
}

/// Extra wrapper classes per field, matching the original full-page layout.
fn field_wrapper_extra(field_type: &str, kind: DetailPageKind) -> &'static str {
    if kind == DetailPageKind::Event && choice_field(field_type, kind).is_some() {
        return "mb-2";
    }

    match field_type {
        "city" | "state" | "zip" => "inline",
        "url" | "tags" => "mb-4",
        "image" => "flex flex-col max-w-full md:w-[425px]",
        _ => "",
    }
}

/// Fields whose edit button flows inline rather than being corner-positioned.
fn field_inline_button(field_type: &str) -> bool {
    matches!(
        field_type,
        "city"
            | "state"
            | "zip"
            | "mobile_app_url"
            | "mobile_app_url_ios"
            | "mobile_app_url_android"
            | "facebook_page"
            | "twitter_name"
            | "instagram_page"
    )
}

/// The editable fields shown on a detail page, in render order, per kind.
pub fn editable_field_list(kind: DetailPageKind) -> &'static [&'static str] {
    match kind {
        DetailPageKind::Project => &[
            "presenter",
            "name",
            "url",
            "goal",
            "task",
            "description",
            "entirely_online",
            "location_name",
            "regions_description",
            "location_description",
            "address",
            "city",
            "state",
            "zip",
            "country",
            "how_to_join",
            "video_url",
            "total_expense",
            "time_per_participation",
            "audiences",
            "participation_schedule",
            "mobile_app_url_android",
            "mobile_app_url_ios",
            "mobile_app_url",
            "training_materials",
            "classroom_materials",
            "facebook_page",
            "twitter_name",
            "instagram_page",
            "tags",
        ],
        DetailPageKind::Event => &[
            "presenter",
            "name",
            "formats",
            "programs",
            "venues",
            "topics",
            "url",
            "description",
            "entirely_online",
            "location_name",
            "location_description",
            "address",
            "city",
            "state",
            "zip",
            "country",
            "how_to_join",
            "tags",
        ],
    }
}

/// Render every editable field's display partial from values already loaded by
/// the page (no extra queries — the page's main row SELECT already has them).
/// Both the full page and inline saves render through `format_display_value`, so
/// a saved field always matches a full page render.
pub async fn render_fields(
    target_id: &str,
    kind: DetailPageKind,
    can_edit: bool,
    values: &std::collections::HashMap<&'static str, String>,
) -> std::collections::HashMap<String, FieldDisplay> {
    let mut out = std::collections::HashMap::new();
    for &field_type in editable_field_list(kind) {
        let can_edit = can_edit && !edited_as_location(field_type, kind);
        let value = values.get(field_type).map(String::as_str).unwrap_or("");
        let content_html = format_display_value(field_type, value, target_id, kind, can_edit).await;
        let label = field_meta(field_type, kind)
            .map(|m| m.label)
            .unwrap_or("")
            .to_string();
        out.insert(
            field_type.to_string(),
            FieldDisplay::build(
                target_id.to_string(),
                field_type,
                kind,
                label,
                can_edit,
                content_html,
                value.is_empty(),
            ),
        );
    }
    out
}

// ---------------------------------------------------------------------------
// Form data
// ---------------------------------------------------------------------------

#[derive(serde::Deserialize)]
struct FieldForm {
    #[serde(deserialize_with = "crate::form::deserialize_string_or_vec")]
    value: Vec<String>,
    #[serde(default)]
    image_credit: Option<String>,
    #[serde(default)]
    video_label: Option<String>,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// GET /-detail/:id/field/:field_type — returns edit form HTML
#[handler]
pub async fn get_edit_form(
    Path((id, field_type)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    let kind = resolve_kind(&id).await.map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let (can_edit, is_staff) = check_edit_permission(&id, &user, kind).await.map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }

    let meta = inline_field_meta(&field_type, kind)?;

    let current_value = read_field_value(&id, &field_type, kind)
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;
    let current_value = shown_value(&field_type, current_value, is_staff);

    // For rich text fields, normalize the value to Delta JSON for the Quill editor
    let current_value = if meta.input_kind == FieldInputKind::RichText {
        common::quill::to_delta(&current_value, None).unwrap_or(current_value)
    } else {
        current_value
    };

    // Build supplemental field if applicable
    let supplemental = match field_type.as_str() {
        "image" => {
            let credit = read_field_value(&id, "image_credit", kind)
                .await
                .unwrap_or_default();
            Some(SupplementalField {
                name: "image_credit".to_string(),
                label: field_meta("image_credit", kind)
                    .map_or("Image Credit", |meta| meta.label)
                    .to_string(),
                input_kind: FieldInputKind::Text,
                current_value: credit,
                placeholder: String::new(),
            })
        }
        "video_url" => {
            let label = read_field_value(&id, "video_label", kind)
                .await
                .unwrap_or_default();
            let name = read_field_value(&id, "name", kind)
                .await
                .unwrap_or_default();
            Some(SupplementalField {
                name: "video_label".to_string(),
                label: "How-To Video Label".to_string(),
                input_kind: FieldInputKind::Text,
                current_value: label,
                placeholder: howto_video_default_text(&name),
            })
        }
        _ => None,
    };

    let html = FieldEditForm::new(
        id,
        field_type,
        kind,
        meta,
        current_value,
        supplemental,
        None,
    )
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// PUT /-detail/:id/field/:field_type — save field and return display HTML
#[handler]
pub async fn save_field(
    Path((id, field_type)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<FieldForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    let kind = resolve_kind(&id).await.map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let (can_edit, is_staff) = check_edit_permission(&id, &user, kind).await.map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }

    let meta = inline_field_meta(&field_type, kind)?;

    let target_ulid = Ulid::from_string(&id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    let refusal = match refuse_values(&field_type, kind, &form.value) {
        Some(refusal) => Some(refusal),
        None if kind == DetailPageKind::Event => refuse_event_value(&id, &field_type, &form.value)
            .await
            .map_err(internal_error)?,
        None => refuse_project_value(&id, &field_type, &form.value)
            .await
            .map_err(internal_error)?,
    };

    // Refused, the form comes back as submitted, beside the reason.
    if let Some(refusal) = refusal {
        let html = FieldEditForm::new(
            id,
            field_type,
            kind,
            meta,
            form.value.join(", "),
            None,
            Some(refusal),
        )
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?
        .render_once()
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

        return Ok(Html(html).into_response());
    }

    let source = edit_source(is_staff);

    // Staff's own tags stay through anyone else's change to the tags.
    let values = match field_type.as_str() {
        "tags" => {
            let typed = form.value.join(",");
            let stored = read_field_value(&id, "tags", kind)
                .await
                .map_err(internal_error)?;
            let mut tags: Vec<String> = crate::tag::as_set_by(
                crate::tag::split(&typed),
                crate::tag::split(&stored),
                is_staff,
            )
            .into_iter()
            .map(|tag| tag.to_string())
            .collect();
            tags.sort();
            vec![tags.join(", ")]
        }
        _ => form.value.clone(),
    };

    match kind {
        DetailPageKind::Project => {
            save_project_field(target_ulid, &field_type, &values, source).await
        }
        DetailPageKind::Event => save_event_field(target_ulid, &field_type, &values).await,
    }
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    // Save supplemental fields
    for (name, value) in [
        ("image_credit", &form.image_credit),
        ("video_label", &form.video_label),
    ] {
        let Some(value) = value else { continue };
        let values = vec![value.clone()];
        match kind {
            DetailPageKind::Project => save_project_field(target_ulid, name, &values, source).await,
            DetailPageKind::Event => save_event_field(target_ulid, name, &values).await,
        }
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;
    }

    // Log activity
    let action = edit_action(kind, source);
    let _ = log_activity(None, action, user.user_id, target_ulid, field_type.clone()).await;

    // Return updated display
    let html = current_field_display(&id, &field_type, kind, true, is_staff)
        .await
        .map_err(internal_error)?
        .render_once()
        .map_err(internal_error)?;

    Ok(Html(html).into_response())
}

/// GET /-detail/:id/field/:field_type/display — returns display HTML with edit marker
#[handler]
pub async fn get_display(
    Path((id, field_type)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let kind = resolve_kind(&id).await.map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let (can_edit, is_staff) = match user_info.as_deref() {
        Some(user) => check_edit_permission(&id, user, kind)
            .await
            .unwrap_or((false, false)),
        None => (false, false),
    };

    if field_meta(&field_type, kind).is_none() {
        return Err(poem::Error::from_string(
            "Unknown field",
            poem::http::StatusCode::BAD_REQUEST,
        ));
    }

    let html = current_field_display(&id, &field_type, kind, can_edit, is_staff)
        .await
        .map_err(internal_error)?
        .render_once()
        .map_err(internal_error)?;

    Ok(Html(html).into_response())
}

/// The display of the `kind` of page `id`'s field `field_type` as it now
/// stands to someone, staff or not (`is_staff`), offered for editing when
/// `can_edit` and it's edited on its own.
async fn current_field_display(
    id: &str,
    field_type: &str,
    kind: DetailPageKind,
    can_edit: bool,
    is_staff: bool,
) -> Result<FieldDisplay, Error> {
    let can_edit = can_edit && !edited_as_location(field_type, kind);
    let label = field_meta(field_type, kind).map_or("", |meta| meta.label);
    let value = shown_value(
        field_type,
        read_field_value(id, field_type, kind).await?,
        is_staff,
    );
    let html = format_display_value(field_type, &value, id, kind, can_edit).await;
    Ok(FieldDisplay::build(
        id.to_string(),
        field_type,
        kind,
        label.to_string(),
        can_edit,
        html,
        value.is_empty(),
    ))
}

/// The stored `value` of `field_type` as someone, staff or not (`is_staff`),
/// is shown it: staff's own tags are shown to staff alone.
fn shown_value(field_type: &str, value: String, is_staff: bool) -> String {
    match field_type {
        "tags" if !is_staff => crate::tag::split(&value)
            .filter(|tag| crate::tag::shown_to(tag, is_staff))
            .collect::<Vec<_>>()
            .join(", "),
        _ => value,
    }
}

/// The words of the link to a project's How-To Video when its editors chose none.
fn howto_video_default_text(name: &str) -> String {
    format!("How to do {name}")
}

/// The words of the link to a project's How-To Video.
fn howto_video_text(label: &str, name: &str) -> String {
    let label = label.trim();
    if label.is_empty() {
        howto_video_default_text(name)
    } else {
        label.to_string()
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn ribbon_box(label: &str, content: impl std::fmt::Display) -> String {
    format!(
        r#"<div class="border border-linework rounded-sm bg-primary-light mb-4"><dl><dt class="ribbon-project bg-primary-dark text-white">{label}</dt><dd class="p-4">{content}</dd></dl></div>"#
    )
}

fn ribbon_subbox(label: &str, content: impl std::fmt::Display) -> String {
    format!(
        r#"<dl class="border-t border-linework bg-primary-light pb-4"><dt class="ribbon-project ribbon-subproject bg-primary-dark text-white">{label}</dt><dd class="p-4">{content}</dd></dl>"#
    )
}

/// A detail named by `label`, its value's HTML beside it, as the event page's
/// rows of answers read ("Admission: Free").
fn labelled_row(label: &str, value_html: String) -> String {
    format!(
        r#"<div class="mb-2 flex flex-wrap gap-x-2"><span class="font-semibold">{}:</span><span>{value_html}</span></div>"#,
        html_escape(label)
    )
}

fn not_set() -> &'static str {
    r#"<span class="edit-only text-gray-400 italic">(not set)</span>"#
}

/// Format a field value for display as HTML
async fn format_image_display(target_id: &str, value: &str, kind: DetailPageKind) -> String {
    if value.is_empty() {
        return r#"<div class="rounded-sm border border-linework bg-gray-100 h-48 flex items-center justify-center text-gray-400 italic">(not set)</div>"#.to_string();
    }
    let credit = read_field_value(target_id, "image_credit", kind)
        .await
        .unwrap_or_default();
    let mut html = format!(
        r#"<img class="rounded-sm border border-linework" src="{}" alt="">"#,
        html_escape(value)
    );
    if !credit.is_empty() {
        html.push_str(&format!(
            r#"<span class="block text-center text-xs text-[#ccc]">{}</span>"#,
            html_escape(&credit)
        ));
    }
    html
}

// SVG glyphs reused from the full-page detail template, kept as constants so the
// inline-edit partial and the page render byte-identical markup.
const SVG_LINK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 512" class="fill-primary-action w-4"><path d="M579.8 267.7c56.5-56.5 56.5-148 0-204.5c-50-50-128.8-56.5-186.3-15.4l-1.6 1.1c-14.4 10.3-17.7 30.3-7.4 44.6s30.3 17.7 44.6 7.4l1.6-1.1c32.1-22.9 76-19.3 103.8 8.6c31.5 31.5 31.5 82.5 0 114L422.3 334.8c-31.5 31.5-82.5 31.5-114 0c-27.9-27.9-31.5-71.8-8.6-103.8l1.1-1.6c10.3-14.4 6.9-34.4-7.4-44.6s-34.4-6.9-44.6 7.4l-1.1 1.6C206.5 251.2 213 330 263 380c56.5 56.5 148 56.5 204.5 0L579.8 267.7zM60.2 244.3c-56.5 56.5-56.5 148 0 204.5c50 50 128.8 56.5 186.3 15.4l1.6-1.1c14.4-10.3 17.7-30.3 7.4-44.6s-30.3-17.7-44.6-7.4l-1.6 1.1c-32.1 22.9-76 19.3-103.8-8.6C74 372 74 321 105.5 289.5L217.7 177.2c31.5-31.5 82.5-31.5 114 0c27.9 27.9 31.5 71.8 8.6 103.9l-1.1 1.6c-10.3 14.4-6.9 34.4 7.4 44.6s34.4 6.9 44.6-7.4l1.1-1.6C433.5 260.8 427 182 377 132c-56.5-56.5-148-56.5-204.5 0L60.2 244.3z"/></svg>"##;
const SVG_ANDROID: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 299.679 299.679" class="fill-primary-action h-8"><path d="M181.122 299.679c10.02 0 18.758-8.738 18.758-18.758v-43.808h12.525c7.516 0 12.525-5.011 12.525-12.525V99.466H74.749v125.123c0 7.515 5.01 12.525 12.525 12.525H99.8v43.808c0 10.02 8.736 18.758 18.758 18.758 10.019 0 18.756-8.738 18.756-18.758v-43.808h25.051v43.808c-.001 10.019 8.737 18.757 18.757 18.757z"/></svg>"##;
const SVG_IOS: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 384 512" class="h-8 fill-primary-action"><path d="M318.7 268.7c-.2-36.7 16.4-64.4 50-84.8-18.8-26.9-47.2-41.7-84.7-44.6-35.5-2.8-74.3 20.7-88.5 20.7-15 0-49.4-19.7-76.4-19.7C63.3 141.2 4 184.8 4 273.5q0 39.3 14.4 81.2c12.8 36.7 59 126.7 107.2 125.2 25.2-.6 43-17.9 75.8-17.9 31.8 0 48.3 17.9 76.4 17.9 48.6-.7 90.4-82.5 102.6-119.3-65.2-30.7-61.7-90-61.7-91.9zm-56.6-164.2c27.3-32.4 24.8-61.9 24-72.5-24.1 1.4-52 16.4-67.9 34.9-17.5 19.8-27.8 44.3-25.6 71.9 26.1 2 49.9-11.4 69.5-34.3z"/></svg>"##;
const SVG_FACEBOOK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" class="fill-primary-action h-8"><path d="M64 32C28.7 32 0 60.7 0 96V416c0 35.3 28.7 64 64 64h98.2V334.2H109.4V256h52.8V222.3c0-87.1 39.4-127.5 125-127.5c16.2 0 44.2 3.2 55.7 6.4V172c-6-.6-16.5-1-29.6-1c-42 0-58.2 15.9-58.2 57.2V256h83.6l-14.4 78.2H255V480H384c35.3 0 64-28.7 64-64V96c0-35.3-28.7-64-64-64H64z"/></svg>"##;
const SVG_TWITTER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 448 512" class="fill-primary-action h-8"><path d="M64 32C28.7 32 0 60.7 0 96V416c0 35.3 28.7 64 64 64H384c35.3 0 64-28.7 64-64V96c0-35.3-28.7-64-64-64H64zm297.1 84L257.3 234.6 379.4 396H283.8L209 298.1 123.3 396H75.8l111-126.9L69.7 116h98l67.7 89.5L313.6 116h47.5zM323.3 367.6L153.4 142.9H125.1L296.9 367.6h26.3z"/></svg>"##;
const SVG_INSTAGRAM: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 448 512" class="fill-primary-action h-8"><path d="M194.4 211.7a53.3 53.3 0 1 0 59.3 88.7 53.3 53.3 0 1 0 -59.3-88.7zm142.3-68.4c-5.2-5.2-11.5-9.3-18.4-12c-18.1-7.1-57.6-6.8-83.1-6.5c-4.1 0-7.9 .1-11.2 .1c-3.3 0-7.2 0-11.4-.1c-25.5-.3-64.8-.7-82.9 6.5c-6.9 2.7-13.1 6.8-18.4 12s-9.3 11.5-12 18.4c-7.1 18.1-6.7 57.7-6.5 83.2c0 4.1 .1 7.9 .1 11.1s0 7-.1 11.1c-.2 25.5-.6 65.1 6.5 83.2c2.7 6.9 6.8 13.1 12 18.4s11.5 9.3 18.4 12c18.1 7.1 57.6 6.8 83.1 6.5c4.1 0 7.9-.1 11.2-.1c3.3 0 7.2 0 11.4 .1c25.5 .3 64.8 .7 82.9-6.5c6.9-2.7 13.1-6.8 18.4-12s9.3-11.5 12-18.4c7.2-18 6.8-57.4 6.5-83c0-4.2-.1-8.1-.1-11.4s0-7.1 .1-11.4c.3-25.5 .7-64.9-6.5-83l0 0c-2.7-6.9-6.8-13.1-12-18.4zM448 96c0-35.3-28.7-64-64-64H64C28.7 32 0 60.7 0 96V416c0 35.3 28.7 64 64 64H384c35.3 0 64-28.7 64-64V96zM357 389c-18.7 18.7-41.4 24.6-67 25.9c-26.4 1.5-105.6 1.5-132 0c-25.6-1.3-48.3-7.2-67-25.9s-24.6-41.4-25.8-67c-1.5-26.4-1.5-105.6 0-132c1.3-25.6 7.1-48.3 25.8-67s41.5-24.6 67-25.8c26.4-1.5 105.6-1.5 132 0c25.6 1.3 48.3 7.1 67 25.8s24.6 41.4 25.8 67c1.5 26.3 1.5 105.4 0 131.9c-1.3 25.6-7.1 48.3-25.8 67z"/></svg>"##;

/// The values of `list` that a choice field's value picks, of a page of
/// `kind`: an event's as the event forms offer them ([`crate::event::offered`]),
/// anything else's in list order.
async fn picked_values(list: ChoiceList, value: &str, kind: DetailPageKind) -> Vec<ChoiceValue> {
    let slugs: std::collections::BTreeSet<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
        .collect();

    if slugs.is_empty() {
        return Vec::new();
    }

    let values = match kind {
        DetailPageKind::Event => {
            let picked = slugs.iter().map(|slug| slug.to_string()).collect();
            crate::event::offered(list, &picked).await
        }
        DetailPageKind::Project => ChoiceValue::all(list).await,
    };
    match values {
        Ok(values) => values
            .into_iter()
            .filter(|value| slugs.contains(value.slug.as_str()))
            .collect(),
        Err(err) => {
            tracing::error!("Reading the {list:?} values {slugs:?} failed: {err}");
            Vec::new()
        }
    }
}

/// A row of an event's pills, one per value `picked` from `list`, headed as
/// the event's page heads the list. Picking nothing is a row reading "not set" for
/// an editor, and nothing for anyone else.
fn choice_row(list: ChoiceList, picked: &[ChoiceValue], can_edit: bool) -> String {
    let pills = if !picked.is_empty() {
        picked
            .iter()
            .map(|value| {
                format!(
                    r#"<span class="btn btn-xs btn-secondary">{}</span>"#,
                    html_escape(&value.name)
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else if can_edit {
        not_set().to_string()
    } else {
        return String::new();
    };

    format!(
        r#"<div class="flex flex-wrap items-baseline gap-1"><span class="text-xs font-semibold uppercase tracking-wide text-neutral-mid mr-1">{}</span>{pills}</div>"#,
        html_escape(crate::event::choice_row_heading(list))
    )
}

/// Render the inner content HTML for a field — everything inside the `#field-X`
/// wrapper, excluding the wrapper div and edit button. This is the single source
/// of truth for field display: both the full page (via `EditableFields`)
/// and the inline-edit partial (`save_field`/`get_display`) render through it, so
/// a saved value always matches a full page render.
async fn format_display_value(
    field_type: &str,
    value: &str,
    target_id: &str,
    kind: DetailPageKind,
    can_edit: bool,
) -> String {
    let empty = value.is_empty();
    let esc = || html_escape(value);

    // An event's formats, programs, venues, topics and audience are each a
    // labelled row, of what its organizer chose, in the order the event forms
    // offer them.
    if kind == DetailPageKind::Event
        && let Some(list) = choice_field(field_type, kind)
    {
        let picked = picked_values(list, value, kind).await;
        return choice_row(list, &picked, can_edit);
    }

    match field_type {
        "image" => format_image_display(target_id, value, kind).await,

        // An event's, among its details in the event form's order, named as
        // the form asks for them, as orrery's event page names them.
        "presenter" if kind == DetailPageKind::Event => labelled_row(
            crate::event::PRESENTER_LABEL,
            if empty { not_set().to_string() } else { esc() },
        ),
        "url" if kind == DetailPageKind::Event => labelled_row(
            "Event webpage",
            if empty {
                not_set().to_string()
            } else {
                format!(
                    r#"<a href="{0}" class="text-primary-action underline break-all" target="_blank" rel="noopener">{0}</a>"#,
                    esc()
                )
            },
        ),

        // Hero
        "presenter" => {
            if empty {
                format!(
                    r#"<h2 class="font-condensed uppercase text-sm tracking-wider m-0">{}</h2>"#,
                    not_set()
                )
            } else {
                format!(
                    r#"<h2 class="font-condensed uppercase text-accent1 text-sm tracking-wider m-0">{}</h2>"#,
                    esc()
                )
            }
        }
        "name" => format!(
            r#"<h1 class="text-primary-dark text-xl font-semibold leading-tight">{}</h1>"#,
            esc()
        ),
        "url" => {
            if empty {
                not_set().to_string()
            } else {
                format!(
                    r#"<a href="{0}" class="text-primary-action flex gap-2" target="_blank" rel="noopener">{1}<span class="underline">{0}</span></a>"#,
                    esc(),
                    SVG_LINK
                )
            }
        }

        // Ribbon-box fields (top-level styled blocks)
        "goal" if kind == DetailPageKind::Project => {
            ribbon_box("Goal", if empty { not_set().to_string() } else { esc() })
        }
        "task" if kind == DetailPageKind::Project => {
            ribbon_box("Task", if empty { not_set().to_string() } else { esc() })
        }
        // An event's is named as the event form asks for it.
        "description" => {
            let heading = match kind {
                DetailPageKind::Event => "Event description",
                DetailPageKind::Project => "Description",
            };
            if empty {
                ribbon_box(heading, not_set())
            } else {
                ribbon_box(heading, &crate::rich_text::html(value))
            }
        }
        // Inside the page's "How to Get Started" box, which also carries the
        // guidance the page adds ahead of the project's own instructions.
        "how_to_join" => {
            if empty {
                not_set().to_string()
            } else {
                crate::rich_text::html(value)
            }
        }

        // "Where" box interior — booleans/location/address
        "entirely_online" => {
            if value == "true" {
                r#"<span class="text-sm">Entirely Online: Yes</span>"#.to_string()
            } else if can_edit {
                r#"<span class="text-sm"><span class="edit-only text-gray-400 italic">Entirely Online: No</span></span>"#.to_string()
            } else {
                r#"<span class="text-sm"></span>"#.to_string()
            }
        }
        "location_name" => {
            if !empty {
                format!(r#"<p class="mb-1 font-semibold">{}</p>"#, esc())
            } else if can_edit {
                format!(r#"<p class="mb-1 font-semibold">{}</p>"#, not_set())
            } else {
                String::new()
            }
        }
        "regions_description" => {
            if !empty {
                format!(r#"<p class="mb-1">{}</p>"#, esc())
            } else if can_edit {
                format!(r#"<p class="mb-1">{}</p>"#, not_set())
            } else {
                String::new()
            }
        }
        "location_description" => {
            if !empty {
                format!(r#"<p class="mb-1">{}</p>"#, esc())
            } else if can_edit {
                format!(r#"<p class="mb-1">{}</p>"#, not_set())
            } else {
                String::new()
            }
        }
        "address" => {
            if !empty {
                format!(r#"<p class="mb-1">{}</p>"#, esc())
            } else if can_edit {
                format!(r#"<p class="mb-1">{}</p>"#, not_set())
            } else {
                String::new()
            }
        }
        "city" | "state" | "zip" => {
            if !empty {
                esc()
            } else if can_edit {
                not_set().to_string()
            } else {
                String::new()
            }
        }
        "country" => {
            if !empty {
                format!(r#"<p class="mb-2">{}</p>"#, esc())
            } else if can_edit {
                format!(r#"<p class="mb-2">{}</p>"#, not_set())
            } else {
                String::new()
            }
        }

        // More Info accordion interior fields (sub-boxes)
        "video_url" => ribbon_subbox(
            "How-To Video",
            if empty {
                not_set().to_string()
            } else {
                let label = read_field_value(target_id, "video_label", kind)
                    .await
                    .unwrap_or_default();
                let name = read_field_value(target_id, "name", kind)
                    .await
                    .unwrap_or_default();
                format!(
                    r#"<a href="{}" class="text-primary-action hover:underline" target="_blank" rel="noopener">{}</a>"#,
                    esc(),
                    html_escape(&howto_video_text(&label, &name))
                )
            },
        ),
        "total_expense" => {
            let content = if empty {
                not_set().to_string()
            } else if let Ok(v) = value.parse::<f64>() {
                if v == 0.0 {
                    "Free".to_string()
                } else {
                    format!("${:.2}", v)
                }
            } else {
                esc()
            };
            ribbon_subbox("Total Expense", content)
        }
        "time_per_participation" => ribbon_subbox(
            "Spend the Time",
            if empty { not_set().to_string() } else { esc() },
        ),
        "audiences" => {
            let values = picked_values(ChoiceList::Audience, value, kind).await;
            let content = if values.is_empty() {
                not_set().to_string()
            } else {
                values
                    .iter()
                    .map(|value| html_escape(&value.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            ribbon_subbox("Ideal Age Group(s)", content)
        }
        "participation_schedule" => ribbon_subbox(
            "Ideal Frequency",
            if empty { not_set().to_string() } else { esc() },
        ),
        "training_materials" => ribbon_subbox(
            "Training Materials",
            if empty {
                not_set().to_string()
            } else {
                format!(
                    r#"<a href="{0}" class="text-primary-action hover:underline" target="_blank" rel="noopener">{0}</a>"#,
                    esc()
                )
            },
        ),
        "classroom_materials" => ribbon_subbox(
            "Classroom Materials",
            if empty {
                not_set().to_string()
            } else {
                format!(
                    r#"<a href="{0}" class="text-primary-action hover:underline" target="_blank" rel="noopener">{0}</a>"#,
                    esc()
                )
            },
        ),

        // App links (inside the "Apps" sub-box) — just the icon link
        "mobile_app_url_android" => {
            if empty {
                String::new()
            } else {
                format!(
                    r#"<a href="{}" class="text-primary-action" target="_blank" rel="noopener">{}</a>"#,
                    esc(),
                    SVG_ANDROID
                )
            }
        }
        "mobile_app_url_ios" => {
            if empty {
                String::new()
            } else {
                format!(
                    r#"<a href="{}" class="text-primary-action" target="_blank" rel="noopener">{}</a>"#,
                    esc(),
                    SVG_IOS
                )
            }
        }
        "mobile_app_url" => {
            if empty {
                String::new()
            } else {
                format!(
                    r#"<a href="{}" class="text-primary-action hover:underline" target="_blank" rel="noopener">Mobile App</a>"#,
                    esc()
                )
            }
        }

        // Social links (inside the "Social Media" sub-box) — just the icon link
        "facebook_page" => {
            if empty {
                String::new()
            } else {
                format!(
                    r#"<a href="https://facebook.com/{}" target="_blank" rel="noopener">{}</a>"#,
                    esc(),
                    SVG_FACEBOOK
                )
            }
        }
        "twitter_name" => {
            if empty {
                String::new()
            } else {
                format!(
                    r#"<a href="https://twitter.com/{}" target="_blank" rel="noopener">{}</a>"#,
                    esc(),
                    SVG_TWITTER
                )
            }
        }
        "instagram_page" => {
            if empty {
                String::new()
            } else {
                format!(
                    r#"<a href="https://instagram.com/{}" target="_blank" rel="noopener">{}</a>"#,
                    esc(),
                    SVG_INSTAGRAM
                )
            }
        }

        // Tags — chips linking to search
        "tags" => {
            if empty {
                not_set().to_string()
            } else {
                let chips = value
                    .split(", ")
                    .map(|t| {
                        format!(
                            r#"<a href="/-search?phrase[]={0}" class="btn btn-xs btn-secondary">{0}</a>"#,
                            html_escape(t)
                        )
                    })
                    .collect::<String>();
                format!(r#"<div class="flex flex-wrap gap-2">{chips}</div>"#)
            }
        }

        // Default: escaped text
        _ => {
            if empty {
                not_set().to_string()
            } else {
                esc()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Event instance management
// ---------------------------------------------------------------------------

/// The event's dates, each on the venue's clocks, naming the zone. To an
/// editor, each can be changed or removed, and another added, one at a time;
/// `editing` is the one being changed or added, open in its form.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_instances.stpl.html")]
pub struct InstancesDisplay {
    target_id: String,
    instances: Box<[EventInstance]>,
    can_edit: bool,
    zone: Option<TimeZone>,
    editing: Option<InstanceEditor>,
}

impl InstancesDisplay {
    pub fn new(
        target_id: impl Into<String>,
        instances: Box<[EventInstance]>,
        can_edit: bool,
        zone: Option<TimeZone>,
    ) -> Self {
        InstancesDisplay {
            target_id: target_id.into(),
            instances,
            can_edit,
            zone,
            editing: None,
        }
    }

    /// Read the event `id`'s dates and zone.
    async fn load(id: &str, can_edit: bool) -> Result<Self, Error> {
        Ok(InstancesDisplay::new(
            id,
            read_instances(db(), id).await?,
            can_edit,
            crate::event::zone::of_event(id).await?,
        ))
    }

    /// The query naming the saved date in row `index`, which a request to
    /// change or remove it carries, so that the date it acts on is the one
    /// that was shown.
    pub fn row_query(instance: &EventInstance) -> String {
        format!(
            "begin={}&end={}",
            urlencoding::encode(&instance.begin),
            urlencoding::encode(&instance.end)
        )
    }

    fn respond(self) -> poem::Result<poem::Response> {
        Ok(Html(self.render_once().map_err(internal_error)?).into_response())
    }
}

/// One date being changed (`row` is its index) or added (`row` is `None`).
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_instance_edit.stpl.html")]
pub struct InstanceEditor {
    target_id: String,
    row: Option<usize>,
    /// The query naming the saved date being changed.
    row_query: String,
    fields: DateRowFields,
    errors: FormErrors,
}

/// A date's row as an editor submits it. Its controls are named as the
/// shared date row names them without a prefix.
#[derive(serde::Deserialize)]
struct InstanceForm {
    #[serde(default)]
    begin_date: String,
    #[serde(default)]
    begin_time: String,
    #[serde(default)]
    timezone: String,
    #[serde(default)]
    has_end: Option<String>,
    #[serde(default)]
    end_date: String,
    #[serde(default)]
    end_time: String,
}

impl InstanceForm {
    fn row(&self) -> DateRow<'_> {
        DateRow {
            begin_date: &self.begin_date,
            begin_time: &self.begin_time,
            end: self
                .has_end
                .is_some()
                .then_some((self.end_date.as_str(), self.end_time.as_str())),
            timezone: &self.timezone,
        }
    }

    /// The row as submitted, to show again beside why it was refused.
    fn values(&self) -> DateRowValues {
        DateRowValues {
            begin_date: self.begin_date.clone(),
            begin_time: self.begin_time.clone(),
            timezone: self.timezone.clone(),
            has_end: self.has_end.is_some(),
            end_date: self.end_date.clone(),
            end_time: self.end_time.clone(),
        }
    }
}

/// The saved date a request to change or remove one names.
#[derive(serde::Deserialize)]
struct RowKey {
    begin: String,
    end: String,
}

impl RowKey {
    /// The saved date in row `index`, if it is still the date the request
    /// names; a date changed since it was shown is refused rather than
    /// overwritten.
    fn find<'a>(
        &self,
        instances: &'a [EventInstance],
        index: usize,
    ) -> poem::Result<&'a EventInstance> {
        instances
            .get(index)
            .filter(|instance| *instance.begin == self.begin && *instance.end == self.end)
            .ok_or_else(|| {
                poem::Error::from_string(
                    "That date changed while you were editing it. Reload the page to see the dates as they are now.",
                    poem::http::StatusCode::CONFLICT,
                )
            })
    }
}

/// Who may edit the event `id`'s dates: the signed-in `user`, when they may
/// edit the event. Returns whether they edit as staff.
async fn instance_editor(id: &str, user: Option<&BasicInfo>) -> poem::Result<bool> {
    let user = user.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;
    let (can_edit, is_staff) = check_edit_permission(id, user, DetailPageKind::Event)
        .await
        .map_err(internal_error)?;
    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }
    Ok(is_staff)
}

/// The rules' refusal, about the date row's control it names.
fn row_refusal(refusal: Refusal) -> FormError {
    let RulesField::Date(part) = refusal.field else {
        return FormError::general(refusal.message);
    };
    refusal.also.iter().fold(
        FormError::at(part.name(), refusal.message),
        |error, field| match field {
            RulesField::Date(part) => error.also(part.name()),
            _ => error,
        },
    )
}

/// GET /-detail/:id/instances — the event's dates
#[handler]
pub async fn get_instances_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let can_edit = if let Some(ref user) = user_info {
        check_edit_permission(&id, user, DetailPageKind::Event)
            .await
            .map(|(c, _)| c)
            .unwrap_or(false)
    } else {
        false
    };

    InstancesDisplay::load(&id, can_edit)
        .await
        .map_err(internal_error)?
        .respond()
}

/// GET /-detail/:id/instances/new — the dates, with a form to add another
#[handler]
pub async fn new_instance(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    instance_editor(&id, user_info.as_deref()).await?;
    let mut display = InstancesDisplay::load(&id, true)
        .await
        .map_err(internal_error)?;
    let values = DateRowValues {
        timezone: display
            .zone
            .as_ref()
            .and_then(TimeZone::iana_name)
            .unwrap_or_default()
            .to_string(),
        ..DateRowValues::default()
    };
    display.editing = Some(InstanceEditor {
        target_id: id,
        row: None,
        row_query: String::new(),
        fields: DateRowFields::new("", values),
        errors: FormErrors::new(),
    });
    display.respond()
}

/// GET /-detail/:id/instances/:index/edit — the dates, with one open to change
#[handler]
pub async fn edit_instance(
    Path((id, index)): Path<(String, usize)>,
    Query(key): Query<RowKey>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    instance_editor(&id, user_info.as_deref()).await?;
    let mut display = InstancesDisplay::load(&id, true)
        .await
        .map_err(internal_error)?;
    let instance = key.find(&display.instances, index)?;
    display.editing = Some(InstanceEditor {
        target_id: id,
        row: Some(index),
        row_query: InstancesDisplay::row_query(instance),
        fields: DateRowFields::stored(instance, display.zone.as_ref()),
        errors: FormErrors::new(),
    });
    display.respond()
}

/// POST /-detail/:id/instances — add a date
#[handler]
pub async fn add_instance(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<InstanceForm>,
) -> poem::Result<poem::Response> {
    save_instance(id, None, None, user_info, form).await
}

/// PUT /-detail/:id/instances/:index — change a date
#[handler]
pub async fn update_instance(
    Path((id, index)): Path<(String, usize)>,
    Query(key): Query<RowKey>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<InstanceForm>,
) -> poem::Result<poem::Response> {
    save_instance(id, Some(index), Some(key), user_info, form).await
}

/// Add a date, or change the one in row `index`, named by `key`. A date left
/// as it was saved is kept just so; one refused comes back in its form,
/// beside the reason.
async fn save_instance(
    id: String,
    index: Option<usize>,
    key: Option<RowKey>,
    user_info: Option<Arc<BasicInfo>>,
    form: InstanceForm,
) -> poem::Result<poem::Response> {
    let is_staff = instance_editor(&id, user_info.as_deref()).await?;
    let user = user_info.expect("an editor is signed in");
    let target = Ulid::from_string(&id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    let mut display = InstancesDisplay::load(&id, true)
        .await
        .map_err(internal_error)?;
    let stored = match (index, &key) {
        (Some(index), Some(key)) => Some(key.find(&display.instances, index)?.clone()),
        _ => None,
    };

    let reading =
        rules::date_row(form.row(), stored.as_ref(), &Zoned::now()).and_then(
            |reading| match reading {
                RowReading::Blank => Err(rules::some_date(false).unwrap_err()),
                reading => Ok(reading),
            },
        );
    let instance = match reading {
        Ok(RowReading::Dated(instance)) => instance.stored(),
        Ok(_) => return display.respond(), // left as it was
        Err(refusal) => {
            display.editing = Some(InstanceEditor {
                target_id: id,
                row: index,
                row_query: stored
                    .as_ref()
                    .map(InstancesDisplay::row_query)
                    .unwrap_or_default(),
                fields: DateRowFields::new("", form.values()),
                errors: row_refusal(refusal).into(),
            });
            return display.respond();
        }
    };

    let mut instances = display.instances.into_vec();
    match index {
        Some(index) => instances[index] = instance,
        None => instances.push(instance),
    }
    store_instances(target, instances, &user, is_staff).await?;

    InstancesDisplay::load(&id, true)
        .await
        .map_err(internal_error)?
        .respond()
}

/// DELETE /-detail/:id/instances/:index — remove a date
#[handler]
pub async fn delete_instance(
    Path((id, index)): Path<(String, usize)>,
    Query(key): Query<RowKey>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let is_staff = instance_editor(&id, user_info.as_deref()).await?;
    let user = user_info.expect("an editor is signed in");
    let target = Ulid::from_string(&id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    let display = InstancesDisplay::load(&id, true)
        .await
        .map_err(internal_error)?;
    key.find(&display.instances, index)?;
    let mut instances = display.instances.into_vec();
    instances.remove(index);
    rules::some_date(!instances.is_empty()).map_err(|refusal| {
        poem::Error::from_string(refusal.message, poem::http::StatusCode::BAD_REQUEST)
    })?;
    store_instances(target, instances, &user, is_staff).await?;

    InstancesDisplay::load(&id, true)
        .await
        .map_err(internal_error)?
        .respond()
}

/// Save the event `target`'s dates, in date order, and log the change.
async fn store_instances(
    target: Ulid,
    mut instances: Vec<EventInstance>,
    user: &BasicInfo,
    is_staff: bool,
) -> poem::Result<()> {
    instances.sort_by(|a, b| a.begin.cmp(&b.begin));
    EventField::new(
        target,
        EventFieldValue::Instances(instances.into_boxed_slice()),
    )
    .store()
    .await
    .map_err(internal_error)?;
    let _ = log_activity(
        None,
        record_edit(DetailPageKind::Event, is_staff),
        user.user_id,
        target,
        "instances".to_string(),
    )
    .await;
    Ok(())
}

// ---------------------------------------------------------------------------
// Where an event is held, edited as a whole, as orrery's event form edits it
// ---------------------------------------------------------------------------

/// The event page's "Location": the mode it is held in, where that says
/// something ("Virtual", "Anywhere on the planet"), each part of the event's
/// location shown as the page shows a field, and, to an editor, one control
/// to change them all together, with the add event form's location section.
/// Changing where the event is held can change its kinds of venue and
/// whether it is of the Online type too, so a change also replaces those
/// fields' displays (`changed`) out of band.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_location.stpl.html")]
pub struct EventLocationDisplay {
    target_id: String,
    can_edit: bool,
    parts: Vec<FieldDisplay>,
    /// `None` for a saved `location_type` that names no mode.
    mode: Option<LocationMode>,
    also_online: bool,
    has_point: bool,
    region_geojson: Option<String>,
    editing: Option<LocationPicker>,
    errors: FormErrors,
    changed: Vec<FieldDisplay>,
}

/// The fields a change to where an event is held can change besides its
/// location's own parts.
const CHANGED_WITH_LOCATION: &[&str] = &["formats", "programs", "venues"];

impl EventLocationDisplay {
    /// The display of an event's location from the event page's own values;
    /// `field` gives the display of each of its parts.
    pub fn new(
        target_id: String,
        can_edit: bool,
        field: impl Fn(&str) -> FieldDisplay,
        location_type: &str,
        entirely_online: bool,
        also_online: bool,
        has_point: bool,
        region_geojson: Option<String>,
    ) -> Self {
        EventLocationDisplay {
            target_id,
            can_edit,
            parts: LOCATION_PARTS.iter().map(|part| field(part)).collect(),
            mode: LocationMode::of_event(location_type, entirely_online),
            also_online,
            has_point,
            region_geojson,
            editing: None,
            errors: FormErrors::new(),
            changed: Vec::new(),
        }
    }
}

/// Where an event is held, as its editor submits it: the add event form's
/// location section, named as there.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct LocationForm {
    location_mode: String,
    location_name: String,
    address: String,
    city: String,
    state: String,
    zip: String,
    country: String,
    latitude: String,
    longitude: String,
    location_description: String,
    regions: String,
    place_query: String,
    /// The kind of venue chosen, empty for none.
    venue: String,
}

impl LocationForm {
    /// The event `id`'s location as it's saved, to edit.
    async fn of_event(id: &str) -> Result<Self, Error> {
        let event_id = Ulid::from_string(id)?;
        let location = EventLocation::read(event_id).await?;
        let saved = SavedAddress::of_event(id).await?;
        let (latitude, longitude) = saved
            .coordinates
            .map(|(latitude, longitude)| (latitude.to_string(), longitude.to_string()))
            .unwrap_or_default();
        Ok(LocationForm {
            location_mode: LocationMode::of_event(
                &location.location_type,
                location.entirely_online,
            )
            .map(LocationMode::as_str)
            .unwrap_or_default()
            .to_string(),
            location_name: location.location_name,
            address: location.address,
            city: location.city,
            state: location.state,
            zip: location.zip,
            country: location.country,
            latitude,
            longitude,
            location_description: location.location_description,
            regions: location.regions.unwrap_or_default(),
            place_query: String::new(),
            venue: crate::event::first_offered(ChoiceList::EventVenue, &location.venues)
                .await?
                .unwrap_or_default(),
        })
    }

    /// The add event form's location section, holding this location, for an
    /// event saved with the kinds of venue `kept`.
    async fn picker(
        &self,
        kept: &BTreeSet<String>,
        errors: &FormErrors,
    ) -> Result<LocationPicker, Error> {
        Ok(LocationPicker::build(
            &self.location_mode,
            &self.location_name,
            &self.address,
            &self.city,
            &self.state,
            &self.zip,
            &self.country,
            &self.latitude,
            &self.longitude,
            &self.location_description,
            "",
            &self.regions,
        )
        .with_place_query(&self.place_query)
        .for_events()
        .with_venues(
            crate::event::offered(ChoiceList::EventVenue, kept).await?,
            &self.venue,
        )
        .errors(errors))
    }

    /// The location this settles on, by the rules orrery's event form
    /// keeps, or everything that keeps it from being saved. `saved` is the address the event was
    /// saved at, `venues` the kinds of venue picked that are known, and
    /// `ways` how people learn to join it, which a virtual event must keep
    /// one of: that is said of the mode, since this form changes none of
    /// them.
    fn settle(
        &self,
        saved: &SavedAddress,
        venues: &[String],
        ways: WaysToJoin,
    ) -> Result<EventLocation, FormErrors> {
        let refused = |refusal: Refusal| match refusal.field {
            RulesField::HowToJoin => FormError::at("location_mode", refusal.message),
            _ => refusal.into_form_error(0),
        };
        let mut errors = FormErrors::new();
        let Some(mode) =
            errors.take(rules::mode(LocationMode::parse(&self.location_mode)).map_err(refused))
        else {
            return Err(errors);
        };
        errors.take(
            rules::place(
                mode,
                PlaceGiven {
                    location_name: &self.location_name,
                    address: &self.address,
                    city: &self.city,
                    place_query: &self.place_query,
                },
            )
            .map_err(refused),
        );
        errors.take(ways.with_mode(mode).check().map_err(refused));
        errors.take(rules::location_note(mode, &self.location_description).map_err(refused));
        errors.into_result()?;

        Ok(EventLocation::settle(
            LocationInput {
                mode,
                location_name: &self.location_name,
                address: &self.address,
                city: &self.city,
                state: &self.state,
                zip: &self.zip,
                country: &self.country,
                latitude: &self.latitude,
                longitude: &self.longitude,
                location_description: &self.location_description,
                regions: &self.regions,
                venues,
            },
            Some(saved),
        ))
    }
}

impl EventUnit for EventLocationDisplay {
    const NAME: &'static str = "location";
    type Form = LocationForm;
    type Value = EventLocation;

    /// Read the event `id`'s location as it now stands, as someone, staff or
    /// not (`is_staff`), is shown it.
    async fn load(id: &str, can_edit: bool, is_staff: bool) -> Result<Self, Error> {
        let row = sqlx::query!(
            r#"SELECT location_type, entirely_online AS "entirely_online: bool",
                      also_online AS "also_online: bool",
                      point IS NOT NULL AS "has_point: bool",
                      AsGeoJSON(regions) AS "region_geojson: String"
               FROM events WHERE event_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?;
        let mut parts = Vec::with_capacity(LOCATION_PARTS.len());
        for part in LOCATION_PARTS {
            parts.push(
                current_field_display(id, part, DetailPageKind::Event, can_edit, is_staff).await?,
            );
        }
        Ok(EventLocationDisplay {
            target_id: id.to_string(),
            can_edit,
            parts,
            mode: LocationMode::of_event(&row.location_type, row.entirely_online),
            also_online: row.also_online,
            has_point: row.has_point,
            region_geojson: row.region_geojson,
            editing: None,
            errors: FormErrors::new(),
            changed: Vec::new(),
        })
    }

    async fn stored(id: &str) -> Result<EventLocation, Error> {
        EventLocation::read(Ulid::from_string(id)?).await
    }

    async fn form_of(id: &str) -> Result<LocationForm, Error> {
        LocationForm::of_event(id).await
    }

    async fn open(&mut self, form: LocationForm, errors: FormErrors) -> Result<(), Error> {
        let kept = ChoiceValue::of_target(ChoiceList::EventVenue, &self.target_id).await?;
        self.editing = Some(form.picker(&kept, &errors).await?);
        self.errors = errors;
        Ok(())
    }

    async fn settle(
        id: &str,
        form: &LocationForm,
        stored: &EventLocation,
    ) -> Result<Result<EventLocation, FormErrors>, Error> {
        let saved = SavedAddress::of_event(id).await?;
        let venues = ChoiceValue::known(
            ChoiceList::EventVenue,
            answered_venue(&form.venue),
            &stored.venues,
        )
        .await?
        .into_iter()
        .collect::<Vec<_>>();
        let ways = WaysToJoin::of_event(id).await?;
        // Placed before it's stored, so the event's peers are given the point.
        Ok(match form.settle(&saved, &venues, ways) {
            Ok(location) => Ok(location.placed().await),
            Err(errors) => Err(errors),
        })
    }

    fn change(value: EventLocation) -> EventFieldValue {
        EventFieldValue::Location(value)
    }

    /// Where the event is held can change its kinds of venue and whether it
    /// is of the Online type.
    async fn saved(&mut self, id: &str, is_staff: bool) -> Result<(), Error> {
        for field in CHANGED_WITH_LOCATION {
            if editable_field_list(DetailPageKind::Event).contains(field) {
                self.changed.push(
                    current_field_display(id, field, DetailPageKind::Event, true, is_staff)
                        .await?
                        .out_of_band(),
                );
            }
        }
        Ok(())
    }
}

/// GET /-detail/:id/location — where the event is held
#[handler]
pub async fn get_location_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::show::<EventLocationDisplay>(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/location/edit — where the event is held, open to change
#[handler]
pub async fn edit_location(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::edit::<EventLocationDisplay>(&id, user_info.as_deref()).await
}

/// PUT /-detail/:id/location — change where the event is held
#[handler]
pub async fn save_location(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<LocationForm>,
) -> poem::Result<poem::Response> {
    units::save::<EventLocationDisplay>(&id, user_info.as_deref(), form).await
}

/// GET /-detail/:id/admission — what attending the event costs
#[handler]
pub async fn get_admission_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::show::<EventAdmissionDisplay>(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/admission/edit — admission, open to change
#[handler]
pub async fn edit_admission(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::edit::<EventAdmissionDisplay>(&id, user_info.as_deref()).await
}

/// PUT /-detail/:id/admission — change what attending the event costs
#[handler]
pub async fn save_admission(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<units::AdmissionForm>,
) -> poem::Result<poem::Response> {
    units::save::<EventAdmissionDisplay>(&id, user_info.as_deref(), form).await
}

/// GET /-detail/:id/registration — how people sign up for the event
#[handler]
pub async fn get_registration_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::show::<EventRegistrationDisplay>(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/registration/edit — registration, open to change
#[handler]
pub async fn edit_registration(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::edit::<EventRegistrationDisplay>(&id, user_info.as_deref()).await
}

/// PUT /-detail/:id/registration — change how people sign up for the event
#[handler]
pub async fn save_registration(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<units::RegistrationForm>,
) -> poem::Result<poem::Response> {
    units::save::<EventRegistrationDisplay>(&id, user_info.as_deref(), form).await
}

/// GET /-detail/:id/attendance — who can participate in the event
#[handler]
pub async fn get_attendance_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::show::<EventAttendanceDisplay>(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/attendance/edit — who can participate, open to change
#[handler]
pub async fn edit_attendance(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::edit::<EventAttendanceDisplay>(&id, user_info.as_deref()).await
}

/// PUT /-detail/:id/attendance — change who can participate in the event
#[handler]
pub async fn save_attendance(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<units::AttendanceForm>,
) -> poem::Result<poem::Response> {
    units::save::<EventAttendanceDisplay>(&id, user_info.as_deref(), form).await
}

/// GET /-detail/:id/publish — the switch taking a published event out of the
/// listings
#[handler]
pub async fn get_publish_switch(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    publish_switch::show(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/publish/confirm — the switch turned off, asking first
#[handler]
pub async fn confirm_unpublish(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    publish_switch::confirm(&id, user_info.as_deref()).await
}

/// DELETE /-detail/:id/publish — take the event out of the listings
#[handler]
pub async fn unpublish_event(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    publish_switch::unpublish(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/part_of — the larger event the event is part of
#[handler]
pub async fn get_part_of_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::show::<EventPartOfDisplay>(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/part_of/edit — the larger event, open to change
#[handler]
pub async fn edit_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::edit::<EventPartOfDisplay>(&id, user_info.as_deref()).await
}

/// PUT /-detail/:id/part_of — change the larger event the event is part of
#[handler]
pub async fn save_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<units::PartOfForm>,
) -> poem::Result<poem::Response> {
    units::save::<EventPartOfDisplay>(&id, user_info.as_deref(), form).await
}

/// What the part-of editor's search is given: the words typed.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct PartOfSearch {
    q: String,
}

/// GET /-detail/:id/part_of/search?q= — the published events, other than
/// this one, whose names hold the words typed, to pick the larger event from
#[handler]
pub async fn search_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    Query(query): Query<PartOfSearch>,
) -> poem::Result<poem::Response> {
    units::unit_editor::<EventPartOfDisplay>(&id, user_info.as_deref()).await?;
    let q = query.q.trim();
    if q.is_empty() {
        return Ok(Html(String::new()).into_response());
    }
    let events = LargerEvent::search(q, id.parse().ok())
        .await
        .map_err(internal_error)?;
    let html = PartOfResults {
        event_id: id,
        events,
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// What the part-of editor's pick is given: the event picked.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct PartOfPick {
    id: String,
}

/// GET /-detail/:id/part_of/pick?id= — pick the larger event, while it is
/// published: the pick, with the hidden field holding it and the cleared
/// results out of band
#[handler]
pub async fn pick_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    Query(pick): Query<PartOfPick>,
) -> poem::Result<poem::Response> {
    units::unit_editor::<EventPartOfDisplay>(&id, user_info.as_deref()).await?;
    let selected = PartOfSelected::picked(&id, &pick.id)
        .await
        .map_err(internal_error)?;
    let html = PartOfPicked { selected }
        .render_once()
        .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// GET /-detail/:id/part_of/clear — take back the larger event picked
#[handler]
pub async fn clear_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::unit_editor::<EventPartOfDisplay>(&id, user_info.as_deref()).await?;
    let html = PartOfPicked {
        selected: PartOfSelected::none(&id),
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

// ---------------------------------------------------------------------------
// Organizer contacts (projects and events): private (editors-only) inline
// editor. Contact info is never sent to the public — the card is rendered only
// when can_edit, and changes peer through {Project,Event}Field::Contacts.
// The kind is resolved from the target id, so one implementation serves both.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_contacts.stpl.html")]
pub struct ContactsDisplay {
    pub target_id: String,
    pub contacts: Vec<super::detail_page::ContactDisplay>,
    pub can_edit: bool,
}

#[derive(serde::Deserialize)]
struct ContactForm {
    #[serde(default)]
    role: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    affiliation: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    url: String,
}

impl ContactForm {
    /// The email and contact form link, trimmed, when the contact can be
    /// saved for a `kind` of page; otherwise why not, for the editor. An
    /// event's contact is held to orrery's event form's rules: it is named,
    /// and an email or link it was `stored` with and that's left as it was
    /// still reaches it, though it wouldn't pass the checks made since.
    fn reach(&self, kind: DetailPageKind, stored: Option<&Contact>) -> poem::Result<(&str, &str)> {
        let email = self.email.trim();
        let url = self.url.trim();
        let refusal = match kind {
            DetailPageKind::Event => rules::contact(
                &self.name,
                email,
                url,
                stored
                    .map(|contact| (contact.email.as_str(), contact.url.as_deref().unwrap_or(""))),
            )
            .err()
            .map(|refusal| refusal.message.into_owned()),
            DetailPageKind::Project => Unreachable::check(email, url)
                .err()
                .map(|refusal| refusal.message().to_string()),
        };
        match refusal {
            Some(message) => Err(poem::Error::from_string(
                message,
                poem::http::StatusCode::BAD_REQUEST,
            )),
            None => Ok((email, url)),
        }
    }
}

fn parse_contact_role(role: &str) -> ContactRole {
    match role {
        "Manager" => ContactRole::Manager,
        "ContactPerson" => ContactRole::ContactPerson,
        "Technical" => ContactRole::Technical,
        "Notification" => ContactRole::Notification,
        _ => ContactRole::ContactPerson,
    }
}

fn contact_role_str(role: ContactRole) -> &'static str {
    match role {
        ContactRole::Manager => "Manager",
        ContactRole::ContactPerson => "ContactPerson",
        ContactRole::Technical => "Technical",
        ContactRole::Notification => "Notification",
    }
}

fn trimmed_option(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

pub fn contacts_to_display(contacts: &[Contact]) -> Vec<super::detail_page::ContactDisplay> {
    contacts
        .iter()
        .map(|c| super::detail_page::ContactDisplay {
            contact_id: c.contact_id.to_string(),
            name: c.name.clone().unwrap_or_default(),
            affiliation: c.affiliation.clone().unwrap_or_default(),
            email: c.email.clone(),
            phone: c.phone.clone().unwrap_or_default(),
            url: c.url.clone().unwrap_or_default(),
        })
        .collect()
}

// --- Shared helpers used by both the contacts and managers editors ---------

/// Map any displayable error to a 500.
fn internal_error<E: std::fmt::Display>(e: E) -> poem::Error {
    poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
}

/// Resolve the target's kind, confirm the user may edit it, and parse its id.
/// Rejects unauthenticated callers (handled by the caller's `ok_or`) and
/// non-editors (403). Works for both projects and events.
async fn require_editor(
    id: &str,
    user: &BasicInfo,
) -> poem::Result<(DetailPageKind, Ulid, FieldSource)> {
    let kind = resolve_kind(id).await.map_err(internal_error)?;
    let (can_edit, is_staff) = check_edit_permission(id, user, kind)
        .await
        .map_err(internal_error)?;
    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }
    let target = Ulid::from_string(id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;
    Ok((kind, target, edit_source(is_staff)))
}

/// The source an edit on the page is written from: staff edits outrank the
/// project's own people's, and both outrank imports.
fn edit_source(is_staff: bool) -> FieldSource {
    if is_staff {
        FieldSource::Staff
    } else {
        FieldSource::Form
    }
}

/// The activity-log action for an edit of the given kind, written from
/// `source`.
fn edit_action(kind: DetailPageKind, source: FieldSource) -> &'static str {
    record_edit(kind, source == FieldSource::Staff)
}

fn auth_required() -> poem::Error {
    poem::Error::from_string(
        "Authentication required",
        poem::http::StatusCode::UNAUTHORIZED,
    )
}

/// Load the current contact list via the peered field for either kind.
async fn load_contacts(kind: DetailPageKind, target: Ulid) -> Result<Vec<Contact>, Error> {
    match kind {
        DetailPageKind::Event => {
            match EventField::load((target, EventFieldType::Contacts))
                .await?
                .field
            {
                EventFieldValue::Contacts(contacts) => Ok(contacts.into_vec()),
                _ => Ok(Vec::new()),
            }
        }
        DetailPageKind::Project => {
            match ProjectField::load((target, ProjectFieldType::Contacts))
                .await?
                .field
            {
                ProjectFieldValue::Contacts(contacts) => Ok(contacts.into_vec()),
                _ => Ok(Vec::new()),
            }
        }
    }
}

/// Persist a contact list via the peered field for either kind.
async fn store_contacts(
    kind: DetailPageKind,
    target: Ulid,
    contacts: &[Contact],
    source: FieldSource,
) -> Result<(), Error> {
    let boxed = contacts.to_vec().into_boxed_slice();
    match kind {
        DetailPageKind::Event => {
            EventField::new(target, EventFieldValue::Contacts(boxed))
                .store()
                .await
        }
        DetailPageKind::Project => {
            ProjectField::with_source(target, ProjectFieldValue::Contacts(boxed), source)
                .store()
                .await
        }
    }
}

fn contacts_response(target_id: String, contacts: &[Contact]) -> poem::Result<poem::Response> {
    let html = ContactsDisplay {
        target_id,
        contacts: contacts_to_display(contacts),
        can_edit: true,
    }
    .render_once()
    .map_err(internal_error)?;

    Ok(Html(html).into_response())
}

/// POST /-detail/:id/contacts — add an organizer contact (editors only).
#[handler]
pub async fn add_contact(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ContactForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;

    let (email, url) = form.reach(kind, None)?;

    let mut contacts = load_contacts(kind, target).await.map_err(internal_error)?;
    contacts.push(Contact {
        contact_id: Ulid::new(),
        role: parse_contact_role(&form.role),
        name: trimmed_option(&form.name),
        affiliation: trimmed_option(&form.affiliation),
        email: email.to_string(),
        phone: trimmed_option(&form.phone),
        address: trimmed_option(&form.address),
        url: trimmed_option(url),
    });

    store_contacts(kind, target, &contacts, source)
        .await
        .map_err(internal_error)?;

    let _ = log_activity(
        None,
        edit_action(kind, source),
        user.user_id,
        target,
        "contacts".to_string(),
    )
    .await;

    contacts_response(id, &contacts)
}

/// DELETE /-detail/:id/contacts/:contact_id — remove an organizer contact.
#[handler]
pub async fn delete_contact(
    Path((id, contact_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;

    let contacts: Vec<Contact> = load_contacts(kind, target)
        .await
        .map_err(internal_error)?
        .into_iter()
        .filter(|c| c.contact_id.to_string() != contact_id)
        .collect();

    store_contacts(kind, target, &contacts, source)
        .await
        .map_err(internal_error)?;

    let _ = log_activity(
        None,
        edit_action(kind, source),
        user.user_id,
        target,
        "contacts".to_string(),
    )
    .await;

    contacts_response(id, &contacts)
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_contact_edit.stpl.html")]
pub struct ContactEditForm {
    pub target_id: String,
    pub contact_id: String,
    pub role: String,
    pub name: String,
    pub affiliation: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub url: String,
}

/// GET /-detail/:id/contacts — full contacts card (used to refresh / cancel an edit).
#[handler]
pub async fn get_contacts_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, _) = require_editor(&id, &user).await?;
    let contacts = load_contacts(kind, target).await.map_err(internal_error)?;
    contacts_response(id, &contacts)
}

/// GET /-detail/:id/contacts/:contact_id/edit — inline edit form for one contact.
#[handler]
pub async fn get_contact_edit_form(
    Path((id, contact_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, _) = require_editor(&id, &user).await?;

    let contact = load_contacts(kind, target)
        .await
        .map_err(internal_error)?
        .into_iter()
        .find(|c| c.contact_id.to_string() == contact_id)
        .ok_or_else(|| {
            poem::Error::from_string("Contact not found", poem::http::StatusCode::NOT_FOUND)
        })?;

    let html = ContactEditForm {
        target_id: id,
        contact_id,
        role: contact_role_str(contact.role).to_string(),
        name: contact.name.unwrap_or_default(),
        affiliation: contact.affiliation.unwrap_or_default(),
        email: contact.email,
        phone: contact.phone.unwrap_or_default(),
        address: contact.address.unwrap_or_default(),
        url: contact.url.unwrap_or_default(),
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// PUT /-detail/:id/contacts/:contact_id — save edits to a contact.
#[handler]
pub async fn update_contact(
    Path((id, contact_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ContactForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;

    let mut contacts = load_contacts(kind, target).await.map_err(internal_error)?;

    let found = contacts
        .iter_mut()
        .find(|c| c.contact_id.to_string() == contact_id);
    let Some(contact) = found else {
        return Err(poem::Error::from_string(
            "Contact not found",
            poem::http::StatusCode::NOT_FOUND,
        ));
    };
    let (email, url) = form.reach(kind, Some(contact))?;
    contact.role = parse_contact_role(&form.role);
    contact.name = trimmed_option(&form.name);
    contact.affiliation = trimmed_option(&form.affiliation);
    contact.email = email.to_string();
    contact.phone = trimmed_option(&form.phone);
    contact.address = trimmed_option(&form.address);
    contact.url = trimmed_option(url);

    store_contacts(kind, target, &contacts, source)
        .await
        .map_err(internal_error)?;

    let _ = log_activity(
        None,
        edit_action(kind, source),
        user.user_id,
        target,
        "contacts".to_string(),
    )
    .await;

    contacts_response(id, &contacts)
}

// ---------------------------------------------------------------------------
// Facebook promotion (events only): what the organizer said about promoting
// the event on Facebook, private to editors. The admin event page shows the
// same card, so staff read and change it in one place. Changes peer through
// EventField::FacebookEvent.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_facebook.stpl.html")]
pub struct FacebookEventDisplay {
    pub target_id: String,
    /// The answers as stored.
    pub facebook_event: FacebookEvent,
    /// A change that was refused, kept open in the form to be corrected.
    pub refused: Option<RefusedFacebookAnswers>,
}

pub struct RefusedFacebookAnswers {
    pub answers: FacebookEvent,
    pub errors: FormErrors,
}

impl FacebookEventDisplay {
    /// The answers the form starts from: a refused change, or the stored
    /// answers.
    fn form_answers(&self) -> &FacebookEvent {
        self.refused
            .as_ref()
            .map_or(&self.facebook_event, |refused| &refused.answers)
    }
}

/// An event's Facebook answers, via the peered field.
async fn load_facebook_event(event_id: Ulid) -> Result<FacebookEvent, Error> {
    match EventField::load((event_id, EventFieldType::FacebookEvent))
        .await?
        .field
    {
        EventFieldValue::FacebookEvent(facebook_event) => Ok(facebook_event),
        _ => Ok(FacebookEvent::default()),
    }
}

/// PUT /-detail/:id/facebook — record the organizer's Facebook answers
/// (events only, editors only).
#[handler]
pub async fn update_facebook_event(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<FacebookAnswers>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;
    if kind != DetailPageKind::Event {
        return Err(poem::Error::from_string(
            "Only events have Facebook answers",
            poem::http::StatusCode::BAD_REQUEST,
        ));
    }

    let answers = form.facebook_event();

    let display = if let Some(problem) = answers.problem() {
        FacebookEventDisplay {
            target_id: id,
            facebook_event: load_facebook_event(target).await.map_err(internal_error)?,
            refused: Some(RefusedFacebookAnswers {
                answers,
                errors: FormError::at(problem.field, problem.message).into(),
            }),
        }
    } else {
        EventField::new(target, EventFieldValue::FacebookEvent(answers.clone()))
            .store()
            .await
            .map_err(internal_error)?;
        let _ = log_activity(
            None,
            edit_action(kind, source),
            user.user_id,
            target,
            "facebook_event".to_string(),
        )
        .await;
        FacebookEventDisplay {
            target_id: id,
            facebook_event: answers,
            refused: None,
        }
    };

    let html = display.render_once().map_err(internal_error)?;
    Ok(Html(html).into_response())
}

// ---------------------------------------------------------------------------
// Page managers (non-staff editors): private (editors-only) inline editor,
// mirroring contacts. Changes peer through {Project,Event}Field::PageEditorIds.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_managers.stpl.html")]
pub struct ManagersDisplay {
    pub target_id: String,
    pub managers: Vec<super::detail_page::ManagerDisplay>,
    pub can_edit: bool,
    pub error: Option<String>,
}

impl ManagersDisplay {
    /// The managers card of page `target_id`, whose managers are the
    /// accounts `ids`, open to change; `error` tells why the last change was
    /// refused. Each is shown by its email address, or its id when that
    /// can't be found.
    pub async fn of(target_id: String, ids: &[Ulid], error: Option<String>) -> Self {
        let resolved: HashMap<Ulid, String> = resolve_user_names(ids.to_vec())
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();

        let managers = ids
            .iter()
            .map(|uid| super::detail_page::ManagerDisplay {
                user_id: uid.to_string(),
                email: resolved
                    .get(uid)
                    .cloned()
                    .unwrap_or_else(|| uid.to_string()),
            })
            .collect();

        ManagersDisplay {
            target_id,
            managers,
            can_edit: true,
            error,
        }
    }
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_manager_edit.stpl.html")]
pub struct ManagerEditForm {
    pub target_id: String,
    pub user_id: String,
    pub email: String,
}

#[derive(serde::Deserialize)]
struct ManagerForm {
    #[serde(default)]
    email: String,
}

/// Load the current manager (page-editor) ids via the peered field for either kind.
async fn load_manager_ids(kind: DetailPageKind, target: Ulid) -> Result<Vec<Ulid>, Error> {
    match kind {
        DetailPageKind::Event => {
            match EventField::load((target, EventFieldType::PageEditorIds))
                .await?
                .field
            {
                EventFieldValue::PageEditorIds(ids) => Ok(ids.into_vec()),
                _ => Ok(Vec::new()),
            }
        }
        DetailPageKind::Project => {
            match ProjectField::load((target, ProjectFieldType::PageEditorIds))
                .await?
                .field
            {
                ProjectFieldValue::PageEditorIds(ids) => Ok(ids.into_vec()),
                _ => Ok(Vec::new()),
            }
        }
    }
}

/// Persist the manager (page-editor) ids via the peered field for either kind.
async fn store_manager_ids(
    kind: DetailPageKind,
    target: Ulid,
    ids: &[Ulid],
    source: FieldSource,
) -> Result<(), Error> {
    let boxed = ids.to_vec().into_boxed_slice();
    match kind {
        DetailPageKind::Event => {
            EventField::new(target, EventFieldValue::PageEditorIds(boxed))
                .store()
                .await
        }
        DetailPageKind::Project => {
            ProjectField::with_source(target, ProjectFieldValue::PageEditorIds(boxed), source)
                .store()
                .await
        }
    }
}

async fn managers_response(
    target_id: String,
    ids: &[Ulid],
    error: Option<String>,
) -> poem::Result<poem::Response> {
    let html = ManagersDisplay::of(target_id, ids, error)
        .await
        .render_once()
        .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// Resolve an email address to a user id via the user service.
async fn user_id_for_email(email: &str) -> Option<Ulid> {
    let response: UserByEmailResponse = request(
        "user.search.by_email",
        UserByEmailRequest {
            email: email.to_string(),
        },
    )
    .await
    .ok()?;
    if !response.found {
        return None;
    }
    response.user_id.and_then(|s| s.parse::<Ulid>().ok())
}

/// GET /-detail/:id/managers — full managers card.
#[handler]
pub async fn get_managers_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, _) = require_editor(&id, &user).await?;
    let ids = load_manager_ids(kind, target)
        .await
        .map_err(internal_error)?;
    managers_response(id, &ids, None).await
}

/// POST /-detail/:id/managers — grant edit access to the account with this email.
#[handler]
pub async fn add_manager(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ManagerForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;

    let mut ids = load_manager_ids(kind, target)
        .await
        .map_err(internal_error)?;

    let email = form.email.trim();
    if email.is_empty() {
        return managers_response(id, &ids, Some("Enter an email address.".to_string())).await;
    }

    let Some(new_id) = user_id_for_email(email).await else {
        return managers_response(
            id,
            &ids,
            Some(format!("No SciStarter account found for {email}.")),
        )
        .await;
    };

    if !ids.contains(&new_id) {
        ids.push(new_id);
        store_manager_ids(kind, target, &ids, source)
            .await
            .map_err(internal_error)?;
        let _ = log_activity(
            None,
            edit_action(kind, source),
            user.user_id,
            target,
            "managers".to_string(),
        )
        .await;
    }

    managers_response(id, &ids, None).await
}

/// GET /-detail/:id/managers/:user_id/edit — inline edit form (change the account).
#[handler]
pub async fn get_manager_edit_form(
    Path((id, user_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    require_editor(&id, &user).await?;

    let email = if let Ok(uid) = user_id.parse::<Ulid>() {
        resolve_user_names(vec![uid])
            .await
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(|(_, email)| email)
            .unwrap_or_else(|| user_id.clone())
    } else {
        user_id.clone()
    };

    let html = ManagerEditForm {
        target_id: id,
        user_id,
        email,
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// PUT /-detail/:id/managers/:user_id — replace this manager with the account for a new email.
#[handler]
pub async fn update_manager(
    Path((id, user_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ManagerForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;

    let mut ids = load_manager_ids(kind, target)
        .await
        .map_err(internal_error)?;

    let email = form.email.trim();
    let Some(new_id) = user_id_for_email(email).await else {
        return managers_response(
            id,
            &ids,
            Some(format!("No SciStarter account found for {email}.")),
        )
        .await;
    };

    // Drop the edited entry (and any existing copy of the new account), then
    // add the new account once — leaving exactly one entry for it.
    ids.retain(|uid| uid.to_string() != user_id && *uid != new_id);
    ids.push(new_id);

    store_manager_ids(kind, target, &ids, source)
        .await
        .map_err(internal_error)?;

    let _ = log_activity(
        None,
        edit_action(kind, source),
        user.user_id,
        target,
        "managers".to_string(),
    )
    .await;

    managers_response(id, &ids, None).await
}

/// DELETE /-detail/:id/managers/:user_id — revoke edit access.
#[handler]
pub async fn delete_manager(
    Path((id, user_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (kind, target, source) = require_editor(&id, &user).await?;

    let ids: Vec<Ulid> = load_manager_ids(kind, target)
        .await
        .map_err(internal_error)?
        .into_iter()
        .filter(|uid| uid.to_string() != user_id)
        .collect();

    store_manager_ids(kind, target, &ids, source)
        .await
        .map_err(internal_error)?;

    let _ = log_activity(
        None,
        edit_action(kind, source),
        user.user_id,
        target,
        "managers".to_string(),
    )
    .await;

    managers_response(id, &ids, None).await
}

// ---------------------------------------------------------------------------
// Participant files (Additional Resources): inline name -> URL list editor,
// gated by the same can_edit permission as the other detail-page fields.
// Rows are identified by their position (index) in the list.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_participant_files.stpl.html")]
pub struct ParticipantFilesDisplay {
    pub target_id: String,
    pub files: Vec<ParticipantFile>,
    pub can_edit: bool,
}

#[derive(serde::Deserialize)]
struct ParticipantFileForm {
    name: String,
    url: String,
}

/// Require that the request comes from a user who may edit this project,
/// returning a 401/403 otherwise, and the source their edits are written
/// from.
async fn require_project_editor(
    id: &str,
    user_info: &Option<std::sync::Arc<BasicInfo>>,
) -> poem::Result<FieldSource> {
    let user = user_info.as_ref().ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;

    let (can_edit, is_staff) = check_edit_permission(id, user, DetailPageKind::Project)
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }

    Ok(edit_source(is_staff))
}

async fn load_participant_files(id: &str) -> poem::Result<Vec<ParticipantFile>> {
    let ulid = Ulid::from_string(id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    let field = ProjectField::load((ulid, ProjectFieldType::ParticipantFiles))
        .await
        .map_err(|e| {
            poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
        })?;

    Ok(match field.field {
        ProjectFieldValue::ParticipantFiles(files) => files.into_vec(),
        _ => Vec::new(),
    })
}

/// Persist the list and return the freshly rendered editor fragment. Called
/// only from edit handlers, so `can_edit` is necessarily true.
async fn store_and_render_participant_files(
    id: &str,
    files: Vec<ParticipantFile>,
    source: FieldSource,
) -> poem::Result<poem::Response> {
    let ulid = Ulid::from_string(id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    ProjectField::with_source(
        ulid,
        ProjectFieldValue::ParticipantFiles(files.clone().into_boxed_slice()),
        source,
    )
    .store()
    .await
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let html = ParticipantFilesDisplay {
        target_id: id.to_string(),
        files,
        can_edit: true,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

fn log_project_edit(
    user_info: &Option<std::sync::Arc<BasicInfo>>,
    id: &str,
    source: FieldSource,
    detail: String,
) {
    if let (Some(user), Ok(ulid)) = (user_info.as_ref(), Ulid::from_string(id)) {
        let user_id = user.user_id;
        let action = edit_action(DetailPageKind::Project, source);
        tokio::spawn(async move {
            let _ = log_activity(None, action, user_id, ulid, detail).await;
        });
    }
}

/// GET /-detail/:id/participant-files — full Additional Resources fragment.
#[handler]
pub async fn get_participant_files_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let can_edit = if let Some(ref user) = user_info {
        check_edit_permission(&id, user, DetailPageKind::Project)
            .await
            .map(|(c, _)| c)
            .unwrap_or(false)
    } else {
        false
    };

    let files = load_participant_files(&id).await?;

    let html = ParticipantFilesDisplay {
        target_id: id,
        files,
        can_edit,
    }
    .render_once()
    .map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Html(html).into_response())
}

/// POST /-detail/:id/participant-files — add a resource.
#[handler]
pub async fn add_participant_file(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ParticipantFileForm>,
) -> poem::Result<poem::Response> {
    let source = require_project_editor(&id, &user_info).await?;

    let mut files = load_participant_files(&id).await?;
    let new_file = ParticipantFile {
        name: form.name.trim().to_string(),
        url: form.url.trim().to_string(),
    };
    if !new_file.url.is_empty() {
        files.push(new_file);
    }

    log_project_edit(&user_info, &id, source, "add=participant_files".to_string());
    store_and_render_participant_files(&id, files, source).await
}

/// PUT /-detail/:id/participant-files/:index — edit a resource in place.
#[handler]
pub async fn update_participant_file(
    Path((id, index)): Path<(String, usize)>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ParticipantFileForm>,
) -> poem::Result<poem::Response> {
    let source = require_project_editor(&id, &user_info).await?;

    let mut files = load_participant_files(&id).await?;
    if index >= files.len() {
        return Err(poem::Error::from_string(
            "Resource not found",
            poem::http::StatusCode::NOT_FOUND,
        ));
    }
    files[index] = ParticipantFile {
        name: form.name.trim().to_string(),
        url: form.url.trim().to_string(),
    };

    log_project_edit(
        &user_info,
        &id,
        source,
        format!("participant_files[{}]", index),
    );
    store_and_render_participant_files(&id, files, source).await
}

/// DELETE /-detail/:id/participant-files/:index — remove a resource.
#[handler]
pub async fn delete_participant_file(
    Path((id, index)): Path<(String, usize)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let source = require_project_editor(&id, &user_info).await?;

    let mut files = load_participant_files(&id).await?;
    if index < files.len() {
        files.remove(index);
    }

    log_project_edit(
        &user_info,
        &id,
        source,
        format!("remove=participant_files[{}]", index),
    );
    store_and_render_participant_files(&id, files, source).await
}

// ---------------------------------------------------------------------------
// Additional fields (bottom accordion for editors)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AdditionalField {
    pub field_type: String,
    pub label: String,
    pub current_value: String,
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_additional_fields.stpl.html")]
pub struct AdditionalFieldsDisplay {
    pub target_id: String,
    pub fields: Vec<AdditionalField>,
}

/// Project additional field types (not displayed on the main page)
static PROJECT_ADDITIONAL_FIELDS: &[&str] = &[
    "status",
    "difficulty",
    "search_terms",
    "signup_url",
    "opengraph_description",
    "begin",
    "end",
    "project_timing",
    "year_started",
    "participation_degree",
    "on_demand",
    "in_person",
    "indoors",
    "outdoors",
    "materials",
    "gear",
    "outcomes_label",
    "outcomes_link",
    "time_required",
    "consent_statement",
    "data_publication_url",
    "data_license",
    "university_affiliation",
];

/// Event additional field types
static EVENT_ADDITIONAL_FIELDS: &[&str] = &["status"];

/// Load additional fields for the bottom accordion
pub async fn load_additional_fields(
    target_id: &str,
    kind: DetailPageKind,
) -> Result<Vec<AdditionalField>, Error> {
    let field_types: &[&str] = match kind {
        DetailPageKind::Project => PROJECT_ADDITIONAL_FIELDS,
        DetailPageKind::Event => EVENT_ADDITIONAL_FIELDS,
    };

    let mut fields = Vec::new();
    for &ft in field_types {
        if let Some(meta) = field_meta(ft, kind) {
            let value = read_field_value(target_id, ft, kind)
                .await
                .unwrap_or_default();
            fields.push(AdditionalField {
                field_type: ft.to_string(),
                label: meta.label.to_string(),
                current_value: value,
            });
        }
    }
    Ok(fields)
}

#[cfg(test)]
mod howto_video_tests {
    use super::*;
    use assert2::check;

    #[test]
    fn a_chosen_label_words_the_link() {
        check!(howto_video_text("Watch the tutorial", "Fern Watch") == "Watch the tutorial");
    }

    #[test]
    fn without_a_label_the_link_names_the_project() {
        check!(howto_video_text("", "Fern Watch") == "How to do Fern Watch");
        check!(howto_video_text("   ", "Fern Watch") == "How to do Fern Watch");
    }

    #[test]
    fn the_edit_form_offers_the_video_and_its_label_together() {
        let html = FieldEditForm {
            target_id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            field_type: "video_url".to_string(),
            label: "How-To Video".to_string(),
            input_kind: FieldInputKind::Url,
            checkboxes: None,
            current_value: "https://example.org/ferns".to_string(),
            supplemental: Some(SupplementalField {
                name: "video_label".to_string(),
                label: "How-To Video Label".to_string(),
                input_kind: FieldInputKind::Text,
                current_value: String::new(),
                placeholder: howto_video_default_text("Fern Watch"),
            }),
            refusal: None,
        }
        .render_once()
        .unwrap();

        check!(html.contains(">How-To Video<"));
        check!(html.contains(">How-To Video Label<"));
        check!(html.contains(r#"name="video_label""#));
        check!(html.contains(r#"placeholder="How to do Fern Watch""#));
    }

    #[test]
    fn the_form_carries_the_label_to_the_save() {
        let form: FieldForm =
            serde_qs::from_str("value=https%3A%2F%2Fexample.org&video_label=Fern+basics").unwrap();

        check!(form.video_label.as_deref() == Some("Fern basics"));
        check!(form.image_credit.is_none());
    }
}

#[cfg(test)]
mod choice_field_tests {
    use std::collections::BTreeSet;

    use super::*;
    use assert2::check;

    fn value(list: ChoiceList, slug: &str, name: &str) -> ChoiceValue {
        ChoiceValue {
            list,
            slug: slug.to_string(),
            name: name.to_string(),
            position: 0,
            orrery_id: None,
            deprecated: None,
        }
    }

    fn form(field_type: &str, list: ChoiceList, checkboxes: ChoiceCheckboxes) -> FieldEditForm {
        FieldEditForm {
            target_id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
            field_type: field_type.to_string(),
            label: list.label().to_string(),
            input_kind: FieldInputKind::MultiCheckbox(list),
            checkboxes: Some(checkboxes),
            current_value: String::new(),
            supplemental: None,
            refusal: None,
        }
    }

    fn picked(slugs: &[&str]) -> BTreeSet<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    #[test]
    fn a_choice_field_ticks_what_is_picked() {
        let values = vec![
            value(ChoiceList::EventFormat, "bioblitz", "BioBlitz"),
            value(
                ChoiceList::EventFormat,
                "talk-science-cafe",
                "talk/science cafe",
            ),
            value(ChoiceList::EventFormat, "webinar", "Webinar"),
        ];
        let checkboxes =
            ChoiceCheckboxes::new("value", values, picked(&["bioblitz", "webinar"]), None);
        let html = form("formats", ChoiceList::EventFormat, checkboxes)
            .render_once()
            .unwrap();

        check!(html.contains(r#"value="bioblitz" checked"#));
        check!(html.contains(r#"value="webinar" checked"#));
        check!(html.contains(r#"value="talk-science-cafe">"#));
        check!(html.contains("talk/science cafe"));
        check!(!html.contains("disabled"));
        check!(!html.contains("<legend>"));
        check!(!html.contains(r#"role="alert""#));
    }

    #[test]
    fn checkboxes_with_a_legend_are_a_fieldset() {
        let values = vec![value(ChoiceList::EventVenue, "library", "library")];
        let html = ChoiceCheckboxes::new("venues", values, picked(&[]), None)
            .with_legend(ChoiceList::EventVenue.heading())
            .render_once()
            .unwrap();

        check!(html.contains("<legend>Kind of venue</legend>"));
        check!(html.contains(r#"name="venues[]" value="library">"#));
    }

    #[test]
    fn at_the_limit_the_boxes_left_are_disabled() {
        let values = ["birds", "climate", "insects", "oceans"]
            .iter()
            .map(|slug| value(ChoiceList::Topic, slug, slug))
            .collect();
        let limit = pick_limit(DetailPageKind::Event, ChoiceList::Topic);
        check!(limit == Some(3));

        let checkboxes = ChoiceCheckboxes::new(
            "value",
            values,
            picked(&["birds", "climate", "insects"]),
            limit,
        );
        let html = form("topics", ChoiceList::Topic, checkboxes)
            .render_once()
            .unwrap();

        check!(html.contains(r#"data-pick-limit="3""#));
        check!(html.contains(r#"value="birds" checked"#));
        check!(html.contains(r#"value="oceans" disabled"#));
        check!(!html.contains("<legend>"));
    }

    #[test]
    fn below_the_limit_no_box_is_disabled() {
        let values = ["birds", "climate", "insects"]
            .iter()
            .map(|slug| value(ChoiceList::Topic, slug, slug))
            .collect();
        let checkboxes = ChoiceCheckboxes::new("value", values, picked(&["birds"]), Some(3));
        let html = form("topics", ChoiceList::Topic, checkboxes)
            .render_once()
            .unwrap();

        check!(html.contains(r#"data-pick-limit="3""#));
        check!(!html.contains("disabled"));
    }

    #[test]
    fn a_refused_choice_field_says_why() {
        let values = vec![value(ChoiceList::Topic, "birds", "Birds")];
        let checkboxes = ChoiceCheckboxes::new("value", values, picked(&["birds"]), Some(3));
        let html = FieldEditForm {
            refusal: refuse_values(
                "topics",
                DetailPageKind::Event,
                &["a".into(), "b".into(), "c".into(), "d".into()],
            ),
            ..form("topics", ChoiceList::Topic, checkboxes)
        }
        .render_once()
        .unwrap();

        check!(html.contains(r#"role="alert""#));
        check!(html.contains("Please pick no more than 3 topics."));
        check!(html.contains(r#"value="birds" checked"#));
    }

    #[test]
    fn a_choice_shows_one_row_under_the_question_its_list_answers() {
        let picked = vec![
            value(ChoiceList::EventFormat, "bioblitz", "BioBlitz"),
            value(ChoiceList::EventFormat, "webinar", "Webinar"),
        ];
        let html = choice_row(ChoiceList::EventFormat, &picked, false);

        check!(html.find(">Event format</span>").unwrap() < html.find("BioBlitz").unwrap());
        check!(html.find("BioBlitz").unwrap() < html.find("Webinar").unwrap());
        check!(html.matches("<div ").count() == 1);

        let picked = vec![value(ChoiceList::Topic, "birds", "Birds")];
        check!(choice_row(ChoiceList::Topic, &picked, false).contains(">Topics</span>"));
    }

    #[test]
    fn every_event_choice_field_is_its_own_row_in_the_order_asked() {
        let fields: Vec<&str> = editable_field_list(DetailPageKind::Event)
            .iter()
            .copied()
            .filter(|field| choice_field(field, DetailPageKind::Event).is_some())
            .collect();
        check!(fields == ["formats", "programs", "venues", "topics"]);
        for field in fields {
            check!(field_self_labeled(field, DetailPageKind::Event));
            check!(field_wrapper_extra(field, DetailPageKind::Event) == "mb-2");
        }
    }

    #[test]
    fn visitors_see_what_an_event_picks_from_every_list() {
        let display = |field: &str| {
            FieldDisplay::build(
                "01J0000000000000000000000".to_string(),
                field,
                DetailPageKind::Event,
                "Label".to_string(),
                false,
                "<p>Shown</p>".to_string(),
                false,
            )
            .render_once()
            .unwrap()
        };

        for field in ["formats", "programs", "venues", "topics"] {
            let visitor = display(field);
            check!(visitor.contains("<p>Shown</p>"));
            check!(!visitor.contains("edit-only"));
        }
    }

    #[test]
    fn the_topic_editor_says_how_many_may_be_picked() {
        check!(
            limited_heading(
                "Topics",
                pick_limit(DetailPageKind::Event, ChoiceList::Topic)
            ) == "Topics (up to 3)"
        );
        check!(
            limited_heading(
                "Audience",
                pick_limit(DetailPageKind::Event, ChoiceList::Audience)
            ) == "Audience"
        );
        check!(
            limited_heading(
                "Topics",
                pick_limit(DetailPageKind::Project, ChoiceList::Topic)
            ) == "Topics"
        );
    }

    #[test]
    fn picking_nothing_shows_only_to_an_editor() {
        check!(choice_row(ChoiceList::Audience, &[], false).is_empty());

        let html = choice_row(ChoiceList::Audience, &[], true);
        check!(html.contains(">Recommended ages</span>"));
        check!(html.contains(not_set()));
    }

    #[test]
    fn an_events_audience_is_asked_about_ages() {
        let label = |field, kind| field_meta(field, kind).unwrap().label;
        check!(label("audiences", DetailPageKind::Project) == "Audience");
        check!(
            crate::event::choice_legend(ChoiceList::Audience)
                == "What ages is this event suitable for?"
        );
        check!(crate::event::choice_legend(ChoiceList::EventVenue) == "Kind of venue (optional)");
    }

    #[test]
    fn every_choice_field_is_editable_and_picks_from_its_list() {
        for (field, kind, list) in [
            ("audiences", DetailPageKind::Project, ChoiceList::Audience),
            ("formats", DetailPageKind::Event, ChoiceList::EventFormat),
            ("programs", DetailPageKind::Event, ChoiceList::EventProgram),
            ("venues", DetailPageKind::Event, ChoiceList::EventVenue),
            ("topics", DetailPageKind::Event, ChoiceList::Topic),
        ] {
            check!(choice_field(field, kind) == Some(list));
            check!(editable_field_list(kind).contains(&field));
            let label = match kind {
                DetailPageKind::Event => crate::event::choice_question(list),
                DetailPageKind::Project => list.heading(),
            };
            check!(
                field_meta(field, kind).map(|meta| (meta.label, meta.input_kind))
                    == Some((label, FieldInputKind::MultiCheckbox(list)))
            );
        }
        check!(choice_field("formats", DetailPageKind::Project).is_none());
        check!(field_meta("formats", DetailPageKind::Project).is_none());
    }

    #[test]
    fn an_event_may_have_only_so_many_topics() {
        let topics = |n: usize| (0..n).map(|i| format!("topic-{i}")).collect::<Vec<_>>();

        check!(
            refuse_values(
                "topics",
                DetailPageKind::Event,
                &topics(crate::event::TOPIC_LIMIT)
            )
            .is_none()
        );
        check!(
            refuse_values(
                "topics",
                DetailPageKind::Event,
                &topics(crate::event::TOPIC_LIMIT + 1)
            )
            .is_some()
        );

        // A box ticked twice, or an empty value, is not another topic.
        let mut repeated = topics(crate::event::TOPIC_LIMIT);
        repeated.push(repeated[0].clone());
        repeated.push(String::new());
        check!(refuse_values("topics", DetailPageKind::Event, &repeated).is_none());
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// The event page's "Location" for an event held as given, its venue
    /// named "Town Library".
    fn where_shown(location_type: &str, entirely_online: bool, also_online: bool) -> String {
        let part = |field: &str| {
            let venue = field == "location_name";
            FieldDisplay::build(
                "01HZZZZZZZZZZZZZZZZZZZEVNT".to_string(),
                field,
                DetailPageKind::Event,
                String::new(),
                false,
                if venue {
                    "Town Library".to_string()
                } else {
                    String::new()
                },
                !venue,
            )
        };
        EventLocationDisplay::new(
            "01HZZZZZZZZZZZZZZZZZZZEVNT".to_string(),
            false,
            part,
            location_type,
            entirely_online,
            also_online,
            false,
            None,
        )
        .render_once()
        .unwrap()
    }

    #[test]
    fn a_virtual_event_is_shown_as_virtual_whatever_its_type() {
        use crate::project::location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE};
        for location_type in [ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE, ""] {
            let html = where_shown(location_type, true, false);
            check!(html.contains("Virtual"));
            check!(!html.contains("Anywhere on the planet"));
            check!(!html.contains("Town Library"));
        }
    }

    #[test]
    fn an_event_anywhere_in_person_is_shown_as_anywhere() {
        let html = where_shown(crate::project::location::ANYWHERE, false, false);
        check!(html.contains("Anywhere on the planet"));
        check!(!html.contains("Virtual"));
    }

    #[test]
    fn an_event_in_person_and_online_too_is_also_virtual() {
        let html = where_shown(crate::project::location::AT_AN_ADDRESS, false, true);
        check!(html.contains("Town Library"));
        check!(html.contains("and virtual"));
        check!(!html.contains(">Virtual<"));
    }
}
