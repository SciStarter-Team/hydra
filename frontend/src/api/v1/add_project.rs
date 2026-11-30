//! POST /api/project/add: add a project, or update one the key may write,
//! from a partner's record, as orrery's `project_add` does. The record is
//! the project form's fields, each under the key it's saved by and read as
//! the schema page describes it ([`crate::schema::fields::PROJECT`]), or PPSR
//! Core's names for some of them; and a few keys read in ways of their own
//! ([`OWN_KEYS`]).
//!
//! Everything that can refuse the request is settled before anything is
//! written. A new project is created unpublished, for the reviewers to look
//! over.

use anyhow::Error;
use common::{
    message::{
        log::PageChange,
        user::{
            IdentifierType, UserMatchRequest, UserMatchResponse, ValidateApiKeyRequest,
            ValidateApiKeyResponse,
        },
    },
    service::request,
    shared::db,
    timestring::TimeString,
};
use poem::{IntoResponse, Response, handler, web::Json};
use serde_json::{Map, Value};
use ulid::Ulid;

use super::{
    answered, api_field_refusal, api_refusal, api_scistarter_id, api_text, api_truthy, is_iso_time,
};
use crate::{
    api::fields::{Fixed, FixedAnswers, Kind, Notes, Picked, Read, Refused},
    choice::ChoiceLists,
    contact::FlatContacts,
    page_change::Stored,
    participant_file::ParticipantFile,
    peering::LoadStorePeered,
    project::{
        ProjectPromotionTime, ProjectStatus,
        all::{ProjectAll, persist_new_project},
        field_source::FieldSource,
        investigator::ProjectInvestigator,
        location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE},
        reference::{ProjectReference, ReferenceType},
    },
    schema::fields::{PROJECT, PROJECT_LOCATION_TYPES},
    submission::Submission,
};

/// PPSR Core's fields, and the project fields they write. A field named twice
/// takes the later one's value.
const PPSR_FIELDS: &[(&str, PpsrField)] = &[
    ("ProjectDataProvider", PpsrField::Origin),
    ("ProjectDescription", PpsrField::Description),
    ("ProjectContactName", PpsrField::ContactName),
    ("ProjectCoordinator", PpsrField::ManagerName),
    ("ProjectContactEmail", PpsrField::ContactEmail),
    ("ProjectContactPhone", PpsrField::ContactPhone),
    ("ProjectContactAddress", PpsrField::ContactAddress),
    ("ProjectInstitutionName", PpsrField::Presenter),
    ("ProjectOrganization", PpsrField::Presenter),
    ("ProjectURL", PpsrField::Url),
    ("ProjectFacebook", PpsrField::FacebookPage),
    ("ProjectTwitter", PpsrField::TwitterName),
    ("ProjectKeywords", PpsrField::SearchTerms),
];

#[derive(Debug, Clone, Copy)]
enum PpsrField {
    Origin,
    Description,
    ContactName,
    /// orrery's `manager_name`, an older field the form doesn't show, which
    /// is the manager's name only when there's no `additional_contact_*`.
    ManagerName,
    ContactEmail,
    ContactPhone,
    ContactAddress,
    Presenter,
    Url,
    FacebookPage,
    TwitterName,
    SearchTerms,
}

impl PpsrField {
    fn assign(self, proj: &mut ProjectAll, contacts: &mut FlatContacts, value: String) {
        match self {
            PpsrField::Origin => proj.origin = value,
            PpsrField::Description => proj.description = value,
            PpsrField::ContactName => contacts.contact.name = value,
            PpsrField::ManagerName => contacts.manager.name = value,
            PpsrField::ContactEmail => contacts.contact.email = value,
            PpsrField::ContactPhone => contacts.contact.phone = value,
            PpsrField::ContactAddress => contacts.contact.address = value,
            PpsrField::Presenter => proj.presenter = value,
            PpsrField::Url => proj.url = value,
            PpsrField::FacebookPage => proj.facebook_page = value,
            PpsrField::TwitterName => proj.twitter_name = value,
            PpsrField::SearchTerms => proj.search_terms = value,
        }
    }
}

/// The keys project_add reads besides the form's fields and PPSR Core's:
/// those it reads in ways of its own. Any other key is ignored, and the
/// answer says so.
const OWN_KEYS: &[&str] = &[
    "key",
    "name",
    "ProjectName",
    "guid",
    "ProjectGUID",
    "ProjectGuid",
    "scistarter_id",
    "status",
    "ProjectStatus",
    "difficulty",
    "preregistration",
    "presenting_org",
    "new_member_url",
    "address",
    "location_type",
    "origin",
    "image",
    "extra",
    "tags",
    "regions",
    "border",
    "ProjectCoverageBoundary",
    "ProjectDataLastUpdated",
    "admin_email_hashes",
    "managers",
    "references",
    "investigators",
    GEAR,
];

/// The form's fields read apart from the rest: the name, with the record's
/// identity, and the status, which PPSR Core names too.
const READ_APART: &[&str] = &["name", "status"];

/// An older field the form doesn't show, which the API has long taken.
const GEAR: &str = "gear";

/// The older names of two of the form's fields, each taken when the field's
/// own isn't sent.
const OLDER_NAMES: &[(&str, &str)] = &[
    ("presenting_org", "presenter"),
    ("new_member_url", "signup_url"),
];

/// The keys of `obj` project_add doesn't read, in order.
fn ignored(obj: &Map<String, Value>) -> Vec<String> {
    obj.keys()
        .filter(|key| {
            PROJECT.sent(key).is_none()
                && !OWN_KEYS.contains(&key.as_str())
                && !PPSR_FIELDS.iter().any(|(ppsr, _)| ppsr == key)
        })
        .cloned()
        .collect()
}

/// What a request sends of the project form's fields, read, but for the
/// name, which is read with the record's identity.
struct Sent {
    /// The fields read by their kinds, in the order the page lists them.
    fields: Vec<(&'static str, Read)>,
    status: Option<ProjectStatus>,
    gear: Option<String>,
    managers: Option<Vec<Ulid>>,
    references: Option<Vec<ProjectReference>>,
    investigators: Option<Vec<ProjectInvestigator>>,
}

impl Sent {
    /// Read the fields `obj` sends, refusing any that doesn't hold what its
    /// field may. `status_key` is the key the status is sent under.
    async fn read(
        obj: &Map<String, Value>,
        status_key: &str,
        lists: &ChoiceLists,
        notes: &mut Notes,
    ) -> Result<Result<Sent, Refused>, Error> {
        let status = match obj.get(status_key) {
            None => None,
            Some(value) => {
                let kind = PROJECT
                    .field("status")
                    .expect("status is a project field")
                    .kind;
                match kind.read(status_key, value, lists, notes).await {
                    Ok(Some(Read::Fixed(Some(Fixed::Code(code))))) => {
                        ProjectStatus::from_orrery_code(code)
                    }
                    Ok(_) => None,
                    Err(refused) => return Ok(Err(refused)),
                }
            }
        };

        let mut fields = Vec::new();
        for field in PROJECT.fields() {
            if READ_APART.contains(&field.key) || field.kind == Kind::Special {
                continue;
            }
            let Some(value) = obj.get(field.key) else {
                continue;
            };
            match field.kind.read(field.key, value, lists, notes).await {
                Ok(Some(read)) => fields.push((field.key, read)),
                Ok(None) => {}
                Err(refused) => return Ok(Err(refused)),
            }
        }

        let gear = match obj.get(GEAR) {
            None => None,
            Some(value) => match (Kind::Text { limit: None })
                .read(GEAR, value, lists, notes)
                .await
            {
                Ok(Some(Read::Text(text))) => Some(text),
                Ok(_) => None,
                Err(refused) => return Ok(Err(refused)),
            },
        };

        let managers = match obj.get("managers") {
            None => None,
            Some(value) => match resolve_accounts("managers", value).await? {
                Ok(accounts) => Some(accounts),
                Err(refused) => return Ok(Err(refused)),
            },
        };

        let references = match obj
            .get("references")
            .map(|value| references("references", value))
        {
            None => None,
            Some(Ok(references)) => Some(references),
            Some(Err(refused)) => return Ok(Err(refused)),
        };

        let investigators = match obj
            .get("investigators")
            .map(|value| investigators("investigators", value))
        {
            None => None,
            Some(Ok(investigators)) => Some(investigators),
            Some(Err(refused)) => return Ok(Err(refused)),
        };

        Ok(Ok(Sent {
            fields,
            status,
            gear,
            managers,
            references,
            investigators,
        }))
    }

    /// The field `key`'s value as read, if it was sent.
    fn take(&mut self, key: &str) -> Option<Read> {
        let at = self.fields.iter().position(|(sent, _)| *sent == key)?;
        Some(self.fields.remove(at).1)
    }
}

/// The SciStarter accounts `value` names, by email address, as the project
/// form finds its managers: a list, or text separated by commas or
/// semicolons. Each must name an account: the address as written, or else
/// in lowercase.
async fn resolve_accounts(field: &str, value: &Value) -> Result<Result<Vec<Ulid>, Refused>, Error> {
    let refused = || Refused::new(field, format!("{field} must be a list of email addresses."));
    let names: Vec<String> = match value {
        Value::String(text) => text
            .replace(';', ",")
            .split(',')
            .map(str::to_string)
            .collect(),
        Value::Array(items) => match items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
        {
            Some(names) => names,
            None => return Ok(Err(refused())),
        },
        _ => return Ok(Err(refused())),
    };

    let mut accounts = Vec::new();
    for name in names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
    {
        let mut found = account_with(name).await?;
        if found.is_none() && name.to_lowercase() != name {
            found = account_with(&name.to_lowercase()).await?;
        }
        let Some(account) = found else {
            return Ok(Err(Refused::new(
                field,
                format!("No SciStarter account has the address {name}."),
            )));
        };
        if !accounts.contains(&account) {
            accounts.push(account);
        }
    }
    Ok(Ok(accounts))
}

async fn account_with(email: &str) -> Result<Option<Ulid>, Error> {
    let matched: UserMatchResponse = request(
        "user.match",
        UserMatchRequest {
            identifier: email.to_string(),
            identifier_type: IdentifierType::Email,
        },
    )
    .await?;
    Ok(matched.user_id.and_then(|id| id.parse().ok()))
}

/// A list of objects, each with the text `parts` (and `required`, which each
/// must have), for the references or the investigators: each object's parts,
/// trimmed, in the order of `parts`.
fn rows(
    field: &str,
    value: &Value,
    required: &str,
    parts: &[&str],
) -> Result<Vec<Vec<String>>, Refused> {
    let rows = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Array(rows) if rows.iter().all(Value::is_object) => rows,
        _ => {
            return Err(Refused::new(
                field,
                format!("{field} must be a list of objects."),
            ));
        }
    };
    let mut checked = Vec::new();
    for row in rows {
        let mut texts = Vec::new();
        for part in parts {
            match row.get(*part) {
                None => texts.push(String::new()),
                Some(Value::String(text)) => texts.push(text.trim().to_string()),
                Some(_) => {
                    return Err(Refused::new(
                        field,
                        format!("Each of {field}'s {part} must be text."),
                    ));
                }
            }
        }
        let needed = parts.iter().position(|part| *part == required);
        if needed.is_some_and(|at| texts[at].is_empty()) {
            return Err(Refused::new(
                field,
                format!("Each of {field} needs its {required}."),
            ));
        }
        checked.push(texts);
    }
    Ok(checked)
}

/// The publications about a project, each with its kind (`type`: orrery's
/// number for it, from 0 to 7, or its name), title (`label`) and link
/// (`url`), and a short and a full citation.
fn references(field: &str, value: &Value) -> Result<Vec<ProjectReference>, Refused> {
    let checked = rows(
        field,
        value,
        "label",
        &["label", "url", "citation", "detailed_citation"],
    )?;
    let sent = value.as_array().map(Vec::as_slice).unwrap_or_default();

    let mut references = Vec::new();
    for (row, sent) in checked.into_iter().zip(sent) {
        let reference_type = match sent.get("type") {
            None => Some(ReferenceType::Blog),
            Some(Value::Number(number)) => {
                number.as_i64().and_then(ReferenceType::from_orrery_code)
            }
            Some(Value::String(name)) => ReferenceType::ALL
                .into_iter()
                .find(|kind| kind.as_ref() == name),
            Some(_) => None,
        }
        .ok_or_else(|| {
            Refused::new(
                field,
                format!(
                    "Each of {field}'s type must be a number from 0 to {}.",
                    ReferenceType::ALL.len() - 1
                ),
            )
        })?;
        let [label, url, citation, detailed_citation] =
            <[String; 4]>::try_from(row).expect("four parts");
        if !crate::web_address::is_web_address(&url) {
            return Err(Refused::new(
                field,
                format!("Each of {field} needs a whole web address."),
            ));
        }
        references.push(ProjectReference {
            reference_id: Ulid::new(),
            entity_id: Ulid::default(),
            label,
            reference_type,
            url,
            citation,
            detailed_citation,
            sort_order: 0,
            orrery_id: None,
        });
    }
    Ok(references)
}

/// A project's principal investigators, each with a name and an
/// affiliation.
fn investigators(field: &str, value: &Value) -> Result<Vec<ProjectInvestigator>, Refused> {
    Ok(rows(field, value, "name", &["name", "affiliation"])?
        .into_iter()
        .map(|row| {
            let [name, affiliation] = <[String; 2]>::try_from(row).expect("two parts");
            ProjectInvestigator {
                investigator_id: Ulid::new(),
                entity_id: Ulid::default(),
                name,
                affiliation,
                sort_order: 0,
                orrery_id: None,
            }
        })
        .collect())
}

/// What `answer`, one of `answers`, means; empty for none.
fn meaning(answers: FixedAnswers, answer: Option<Fixed>) -> &'static str {
    answers
        .iter()
        .find(|(each, _)| Some(*each) == answer)
        .map_or("", |(_, meaning)| *meaning)
}

fn promotion_time(answer: Option<Fixed>) -> ProjectPromotionTime {
    match answer {
        Some(Fixed::Word("NEVER")) => ProjectPromotionTime::DoNotPromote,
        Some(Fixed::Word("SPECIFIC")) => ProjectPromotionTime::PreferOnTargetDate,
        _ => ProjectPromotionTime::PromoteAtAnyTime,
    }
}

fn names(picked: Vec<Picked>) -> Box<[String]> {
    picked
        .into_iter()
        .map(|picked| match picked {
            Picked::Entry(_, name) => name.to_string(),
            Picked::Choice(value) => value.name,
        })
        .collect()
}

fn slugs(picked: Vec<Picked>) -> std::collections::BTreeSet<String> {
    picked
        .into_iter()
        .filter_map(|picked| match picked {
            Picked::Choice(value) => Some(value.slug),
            Picked::Entry(..) => None,
        })
        .collect()
}

/// Save what was read for the field `key` to `proj`, or to its contacts in
/// `contacts`; false for a field it isn't how this saves.
fn apply(proj: &mut ProjectAll, contacts: &mut FlatContacts, key: &str, read: Read) -> bool {
    use Read::*;

    match (key, read) {
        ("goal", Text(v)) => proj.goal = v,
        ("task", Text(v)) => proj.task = v,
        ("description", Text(v)) => proj.description = v,
        ("image_credit", Text(v)) => proj.image_credit = v,
        ("presenter", Text(v)) => proj.presenter = v,
        ("audience", Listed(v)) => proj.audience = slugs(v),
        ("how_to_join", Text(v)) => proj.how_to_join = v,
        ("signup_url", Text(v)) => proj.signup_url = v,
        ("participation_schedule", Text(v)) => proj.participation_schedule = v,
        ("time_per_participation", OneListed(v)) => {
            proj.time_per_participation = match v {
                Some(Picked::Entry(id, _)) => id.to_string(),
                Some(Picked::Choice(value)) => value.slug,
                None => String::new(),
            }
        }
        ("difficulty", Fixed(v)) => {
            proj.difficulty = meaning(crate::schema::fields::PROJECT_DIFFICULTIES, v).to_string()
        }
        ("consent_statement", Text(v)) => proj.consent_statement = v,
        ("training_materials", Text(v)) => proj.training_materials = v,
        ("classroom_materials", Text(v)) => proj.classroom_materials = v,
        ("participant_files", Resources(v)) => {
            proj.participant_files = v
                .into_iter()
                .map(|(name, url)| ParticipantFile { name, url })
                .collect()
        }
        ("location_type", Fixed(v)) => {
            proj.location_type = meaning(PROJECT_LOCATION_TYPES, v).to_string()
        }
        ("regions_description", Text(v)) => proj.regions_description = v,
        ("location_description", Text(v)) => proj.location_description = v,
        ("location_name", Text(v)) => proj.location_name = v,
        ("address", Text(v)) => proj.address = v,
        ("city", Text(v)) => proj.city = v,
        ("state", Text(v)) => proj.state = v,
        ("zip", Text(v)) => proj.zip = v,
        ("country", Text(v)) => proj.country = v,
        ("other", Text(v)) => proj.other = v,
        ("location_landuse", Text(v)) => proj.location_landuse = v,
        ("entirely_online", Flag(v)) => proj.entirely_online = v,
        ("on_demand", Flag(v)) => proj.on_demand = v,
        ("in_person", Flag(v)) => proj.in_person = v,
        ("indoors", Flag(v)) => proj.indoors = v,
        ("outdoors", Flag(v)) => proj.outdoors = v,
        ("begin", Time(v)) => proj.begin = v,
        ("end", Time(v)) => proj.end = v,
        ("month_completed", Whole(v)) => proj.month_completed = v.map(|v| v as i32),
        ("year_completed", Whole(v)) => proj.year_completed = v.map(|v| v as i32),
        ("topics", Listed(v)) => proj.topics = slugs(v),
        ("tags", Tags(v)) => proj.tags = v.replacing(&proj.tags),
        ("activities", Listed(v)) => proj.activities = slugs(v),
        ("practices", Listed(v)) => proj.practices = names(v),
        ("practices_how", Text(v)) => proj.practices_how = v,
        ("url", Text(v)) => proj.url = v,
        ("twitter_name", Text(v)) => proj.twitter_name = v,
        ("facebook_page", Text(v)) => proj.facebook_page = v,
        ("instagram_page", Text(v)) => proj.instagram_page = v,
        ("blog_url", Text(v)) => proj.blog_url = v,
        ("video_url", Text(v)) => proj.video_url = v,
        ("video_label", Text(v)) => proj.video_label = v,
        ("total_expense", Amount(v)) => proj.total_expense = v.map(|v| v as f32),
        ("materials", Text(v)) => proj.materials = v,
        ("mobile_app_url_android", Text(v)) => proj.mobile_app_url_android = v,
        ("mobile_app_url_ios", Text(v)) => proj.mobile_app_url_ios = v,
        ("participation_tasks", Listed(v)) => proj.participation_tasks = names(v),
        ("special_skills", Text(v)) => proj.special_skills = v,
        ("part_of", Related(v)) => proj.part_of = v.first().copied(),
        ("associated_projects", Related(v)) => proj.associated_projects = v.into_boxed_slice(),
        ("contact_name", Text(v)) => contacts.contact.name = v,
        ("contact_affiliation", Text(v)) => contacts.contact.affiliation = v,
        ("contact_email", Text(v)) => contacts.contact.email = v,
        ("contact_phone", Text(v)) => contacts.contact.phone = v,
        ("contact_address", Text(v)) => contacts.contact.address = v,
        ("notification_email", Text(v)) => contacts.notification_email = v,
        ("contact_is_manager", Flag(v)) => contacts.contact_is_manager = v,
        ("additional_contact_name", Text(v)) => contacts.additional.name = v,
        ("additional_contact_affiliation", Text(v)) => contacts.additional.affiliation = v,
        ("additional_contact_email", Text(v)) => contacts.additional.email = v,
        ("additional_contact_phone", Text(v)) => contacts.additional.phone = v,
        ("additional_contact_address", Text(v)) => contacts.additional.address = v,
        ("promotion_time", Fixed(v)) => proj.promotion_time = promotion_time(v),
        ("promotion_target", Time(v)) => proj.promotion_target = v,
        ("university_affiliation", Text(v)) => proj.university_affiliation = v,
        ("data_results", Text(v)) => proj.data_results = v,
        ("data_license", Text(v)) => proj.data_license = v,
        ("data_aggregation", Listed(v)) => proj.data_aggregation = names(v),
        ("data_publication_url", Text(v)) => proj.data_publication_url = v,
        ("metadata_publication_url", Text(v)) => proj.metadata_publication_url = v,
        ("data_visualization", Flag(v)) => proj.data_visualization = v,
        ("data_access", Listed(v)) => proj.data_access = names(v),
        ("data_consent", Listed(v)) => proj.data_consent = names(v),
        ("intended_outcomes", Listed(v)) => proj.intended_outcomes = names(v),
        ("outcome_other", Text(v)) => proj.outcome_other = v,
        ("sponsors", Listed(v)) => proj.sponsors = names(v),
        ("stakeholders", Listed(v)) => proj.stakeholders = names(v),
        _ => return false,
    }
    true
}

/// Whether a field is one of the project's contacts.
fn is_contact(key: &str) -> bool {
    key.starts_with("contact_")
        || key.starts_with("additional_contact_")
        || key == "notification_email"
}

/// Where a partner says a project happens.
enum Border {
    Nowhere,
    Address,
    Online,
    Anywhere,
    Regions(String),
}

/// Add a project, or update one the key may write, from a partner's record.
/// A port of orrery's `project_add`.
#[handler]
pub async fn project_add(body: String) -> Result<Response, Error> {
    use poem::http::StatusCode;

    let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(&body) else {
        return Ok(Json(serde_json::json!({
            "result": "error",
            "message": "Unable to parse JSON"
        }))
        .with_status(StatusCode::BAD_REQUEST)
        .into_response());
    };

    let api_key = obj
        .get("key")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if api_key.is_empty() {
        return Ok(api_refusal(StatusCode::FORBIDDEN, "Invalid key"));
    }

    let validation: ValidateApiKeyResponse =
        request("user.api_key.validate", ValidateApiKeyRequest { api_key }).await?;

    let Some(api_user_id) = validation
        .user_id
        .as_deref()
        .and_then(|id| id.parse::<Ulid>().ok())
        .filter(|_| validation.valid)
    else {
        return Ok(api_refusal(StatusCode::FORBIDDEN, "Invalid key"));
    };

    let mut take = |key: &str| obj.remove(key);

    let name_fields = [take("name"), take("ProjectName")];
    let name = name_fields
        .iter()
        .flatten()
        .next()
        .and_then(api_text)
        .unwrap_or_default();

    // PPSR Core spells it ProjectGUID; ProjectGuid is accepted as well,
    // because callers have long sent it that way.
    let guid_fields = [take("guid"), take("ProjectGUID"), take("ProjectGuid")];
    let guid = guid_fields
        .iter()
        .flatten()
        .filter_map(api_text)
        .find(|guid| !guid.is_empty())
        .unwrap_or_default();

    let scistarter_id = api_scistarter_id(take("scistarter_id").as_ref());

    let present = |key: &str| obj.get(key).is_some_and(api_truthy);
    if !present("goal") || !present("task") {
        return Ok(api_refusal(
            StatusCode::BAD_REQUEST,
            "Goal and task are required.",
        ));
    }

    let ignored = ignored(&obj);

    for (older, field) in OLDER_NAMES {
        if let Some(value) = obj
            .get(*older)
            .filter(|_| !obj.contains_key(*field))
            .cloned()
        {
            obj.insert(field.to_string(), value);
        }
    }
    let obj = obj;

    // Checked before any record is looked up or created, so a refused
    // request leaves nothing half-written.
    let status_key = if obj.contains_key("status") {
        "status"
    } else {
        "ProjectStatus"
    };
    let lists = ChoiceLists::load().await?;
    let mut notes = Notes::default();
    let mut sent = match Sent::read(&obj, status_key, &lists, &mut notes).await? {
        Ok(sent) => sent,
        Err(refused) => return Ok(api_field_refusal(&refused.field, &refused.message)),
    };

    // Checked as orrery checks it, though the project keeps its own record of
    // when it was last edited rather than the partner's.
    if let Some(last_updated) = obj.get("ProjectDataLastUpdated")
        && !last_updated.as_str().is_some_and(is_iso_time)
    {
        return Ok(api_refusal(
            StatusCode::BAD_REQUEST,
            "ProjectDataLastUpdated must be an ISO 8601 date and time.",
        ));
    }

    // Find the project the record describes.
    let existing = if !guid.is_empty() {
        sqlx::query_scalar!(
            r#"SELECT project_id AS "project_id!" FROM projects WHERE guid = ?
               ORDER BY created, project_id LIMIT 1"#,
            guid
        )
        .fetch_optional(db())
        .await?
    } else if scistarter_id != 0 {
        let found = sqlx::query_scalar!(
            r#"SELECT project_id AS "project_id!" FROM projects WHERE legacy_id = ? LIMIT 1"#,
            scistarter_id
        )
        .fetch_optional(db())
        .await?;

        if found.is_none() {
            return Ok(api_refusal(
                StatusCode::BAD_REQUEST,
                "scistarter_id does not contain a valid id",
            ));
        }

        found
    } else {
        return Ok(api_refusal(
            StatusCode::BAD_REQUEST,
            "Project GUID is required for new records",
        ));
    };

    let is_new = existing.is_none();

    let mut proj = match existing {
        Some(project_id) => {
            if !crate::api::key_may_write_project(&validation, &project_id).await? {
                let legacy_id = sqlx::query_scalar!(
                    "SELECT legacy_id FROM projects WHERE project_id = ?",
                    project_id
                )
                .fetch_optional(db())
                .await?
                .flatten();

                return Ok(Json(serde_json::json!({
                    "result": "error",
                    "error": 403,
                    "message": "This project already exists in the database, and this key may not change it",
                    "project_id": legacy_id,
                }))
                .with_status(StatusCode::FORBIDDEN)
                .into_response());
            }

            ProjectAll::load(project_id.parse()?).await?
        }
        None => {
            let namesakes = sqlx::query_scalar!(
                r#"SELECT count(*) AS "count!: i64" FROM projects WHERE lower(name) = lower(?)"#,
                name
            )
            .fetch_one(db())
            .await?;

            let mut proj = ProjectAll::default();
            proj.project_id = Ulid::new();
            proj.created = TimeString::now();
            proj.name = name.clone();
            proj.guid = guid.clone();
            proj.duplicate = namesakes > 1;
            proj.page_creator_id = api_user_id;
            proj
        }
    };

    // The image and the coverage, which can refuse the request.
    let image = match obj.get("image") {
        None => None,
        Some(image_url) => {
            let hosted = match image_url.as_str().filter(|url| !url.is_empty()) {
                Some(url) => crate::upload::rehost::rehost_image_url(url, api_user_id).await,
                None => None,
            };

            match hosted {
                Some(hosted) => Some(hosted),
                None => {
                    return Ok(api_refusal(
                        StatusCode::BAD_REQUEST,
                        "Unable to load and process the project image",
                    ));
                }
            }
        }
    };

    let border = obj
        .get("regions")
        .or_else(|| obj.get("border"))
        .or_else(|| obj.get("ProjectCoverageBoundary"));

    let border = match border {
        None => None,
        Some(Value::Null) => Some(Border::Nowhere),
        Some(Value::String(text)) if text.is_empty() || text == "none" => Some(Border::Nowhere),
        Some(Value::String(text)) if text == "address" => Some(Border::Address),
        Some(Value::String(text)) if text == "online" => Some(Border::Online),
        Some(Value::String(text)) if text == "anywhere" => Some(Border::Anywhere),
        Some(value) if crate::coverage::is_global(value) => Some(Border::Anywhere),
        Some(value) => match crate::coverage::multipolygon(db(), value).await {
            Ok(regions) => Some(Border::Regions(regions)),
            Err(crate::coverage::CoverageError::Database(err)) => {
                return Err(anyhow::anyhow!(
                    "examining a partner's coverage failed: {err}"
                ));
            }
            Err(err) => return Ok(api_refusal(StatusCode::BAD_REQUEST, &err.to_string())),
        },
    };

    // The record's fields, in the order orrery's `_write_project` saves
    // them.
    let mut contacts = FlatContacts::of(&proj.contacts);
    let mut contacts_sent = false;
    let text = |key: &str| obj.get(key).and_then(api_text);

    for (key, field) in PPSR_FIELDS {
        if let Some(value) = text(key) {
            field.assign(&mut proj, &mut contacts, value);
            contacts_sent |= matches!(
                field,
                PpsrField::ContactName
                    | PpsrField::ManagerName
                    | PpsrField::ContactEmail
                    | PpsrField::ContactPhone
                    | PpsrField::ContactAddress
            );
        }
    }

    if let Some(status) = sent.status {
        proj.status = status;
    }
    if let Some(difficulty) = sent.take("difficulty") {
        apply(&mut proj, &mut contacts, "difficulty", difficulty);
    }

    // `preregistration` asked for orrery's participation tools, which hydra
    // does not have. A record that sets it is accepted, and the key ignored.
    proj.draft = false;

    if !name.is_empty() {
        proj.name = name;
    }

    if let Some(address) = sent.take("address") {
        proj.location_type = AT_AN_ADDRESS.to_string();
        apply(&mut proj, &mut contacts, "address", address);
    }

    // Said outright, where the project is done outranks what `regions` and
    // `address` imply, so it's saved last.
    let location_type = sent.take("location_type");

    for (key, read) in std::mem::take(&mut sent.fields) {
        contacts_sent |= is_contact(key);
        let applied = apply(&mut proj, &mut contacts, key, read);
        debug_assert!(applied, "{key} is applied");
    }
    if let Some(gear) = sent.gear.take() {
        proj.gear = gear;
    }
    if contacts_sent {
        proj.contacts = contacts.to_contacts(&proj.contacts);
    }

    // `origin` takes precedence over PPSR's ProjectDataProvider, which
    // PPSR_FIELDS has already written. A new project named by neither is
    // labelled with the account that imported it.
    let imported_by = || {
        format!(
            "API import by {}",
            validation
                .email
                .clone()
                .unwrap_or_else(|| api_user_id.to_string())
        )
    };
    if let Some(origin) = text("origin") {
        proj.origin = if origin.is_empty() {
            imported_by()
        } else {
            origin
        };
    } else if is_new && !obj.contains_key("ProjectDataProvider") {
        proj.origin = imported_by();
    }

    if let Some(umbrella) = validation
        .umbrella_project_id
        .as_deref()
        .and_then(|id| id.parse::<Ulid>().ok())
    {
        proj.part_of = Some(umbrella);
    }

    if let Some(image) = image {
        proj.image = image;
    }

    match obj.get("extra") {
        Some(Value::String(extra)) => proj.extra = extra.clone(),
        Some(extra) => proj.extra = extra.to_string(),
        None if is_new => proj.extra = "{}".to_string(),
        None => {}
    }

    if validation.automatic_affiliate {
        proj.is_affiliate = true;
    }

    match border {
        // A new project that says nothing of where it happens is taken to
        // happen anywhere, as CitSci.org's projects need.
        None => {
            if is_new && !obj.contains_key("address") {
                proj.location_type = ANYWHERE.to_string();
            }
        }
        Some(Border::Nowhere) => proj.location_type = String::new(),
        Some(Border::Address) => proj.location_type = AT_AN_ADDRESS.to_string(),
        Some(Border::Online) => {
            proj.location_type = ANYWHERE.to_string();
            proj.entirely_online = true;
        }
        Some(Border::Anywhere) => proj.location_type = ANYWHERE.to_string(),
        Some(Border::Regions(regions)) => {
            proj.location_type = IN_A_RANGE.to_string();
            proj.regions = Some(regions);
        }
    }

    if let Some(location_type) = location_type {
        apply(&mut proj, &mut contacts, "location_type", location_type);
    }

    // Owner and page managers. A new project is the key's own account's,
    // which manages it and goes on doing so; whoever the record's
    // admin_email_hashes name owns it instead, and manages it too. One that
    // was already here, and that nobody owns, becomes the key's account's.
    let mut manager_ids: Vec<Ulid> = proj.page_editor_ids.to_vec();
    if is_new && !manager_ids.contains(&api_user_id) {
        manager_ids.push(api_user_id);
    }
    if let Some(hashes) = obj.get("admin_email_hashes").and_then(|v| v.as_array()) {
        for hash in hashes {
            let Some(hash) = hash.as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let matched: UserMatchResponse = request(
                "user.match",
                UserMatchRequest {
                    identifier: hash.to_string(),
                    identifier_type: IdentifierType::Hashed,
                },
            )
            .await?;
            if let Some(uid) = matched.user_id.and_then(|s| s.parse::<Ulid>().ok()) {
                proj.page_creator_id = uid;
                if !manager_ids.contains(&uid) {
                    manager_ids.push(uid);
                }
            }
        }
    }
    if proj.page_creator_id == Ulid::default() {
        proj.page_creator_id = api_user_id;
        if !manager_ids.contains(&api_user_id) {
            manager_ids.push(api_user_id);
        }
    }

    // The accounts the record names manage the project, as the form sets
    // them, with its owner and the key's own account, which goes on
    // updating it.
    if let Some(managers) = sent.managers.take() {
        manager_ids = managers;
        for kept in [api_user_id, proj.page_creator_id] {
            if !manager_ids.contains(&kept) {
                manager_ids.push(kept);
            }
        }
    }
    proj.page_editor_ids = manager_ids.into_boxed_slice();

    proj.update_source = Some(FieldSource::Api);

    let project_id = proj.project_id;

    let slug = if is_new {
        let submission = Submission::Api {
            key_email: validation.email.clone().unwrap_or_default(),
            notify_reviewers: validation.api_projects_notify_reviewers,
        };
        persist_new_project(proj, false, api_user_id, submission, None).await?
    } else {
        let before = Stored::of_project(project_id).await;
        proj.store().await?;
        if let Err(e) = crate::geocode::place_project(project_id, Some(FieldSource::Api)).await {
            tracing::warn!("Placing project {project_id} failed: {e}");
        }
        let after = Stored::of_project(project_id).await;
        before
            .log_update(
                &after,
                PageChange::ProjectEdit,
                Some(api_user_id),
                project_id,
                "the API",
            )
            .await?;

        let project_id_str = project_id.to_string();
        sqlx::query_scalar!(
            "SELECT slug FROM entities WHERE target = ? LIMIT 1",
            project_id_str
        )
        .fetch_optional(db())
        .await?
        .unwrap_or_else(|| project_id.to_string())
    };

    if let Some(references) = sent.references.take() {
        ProjectReference::replace_for(project_id, references).await?;
    }
    if let Some(investigators) = sent.investigators.take() {
        ProjectInvestigator::replace_for(project_id, investigators).await?;
    }

    let project_id_str = project_id.to_string();
    let legacy_id = sqlx::query_scalar!(
        "SELECT legacy_id FROM projects WHERE project_id = ?",
        project_id_str
    )
    .fetch_optional(db())
    .await?
    .flatten();

    Ok(answered(
        serde_json::json!({
            "result": "success",
            "project_id": legacy_id,
            "project_slug": slug
        }),
        ignored,
        notes,
    ))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;
    use crate::{
        api::fields::Listing,
        choice::{ChoiceList, ChoiceValue},
        schema::fields::Api,
    };

    /// A value of `kind` it takes, with `lists` holding one value of each
    /// list; `None` for a kind that needs the database to read.
    fn sample(kind: Kind) -> Option<Value> {
        Some(match kind {
            Kind::Text { .. } => json!("words"),
            Kind::Link => json!("https://example.org"),
            Kind::Email => json!("a@example.org"),
            Kind::Flag => json!(true),
            // The last, which is never what a new project holds.
            Kind::Fixed(answers) | Kind::Coded { answers, .. } => {
                serde_json::from_str(&answers[answers.len() - 1].0.json()).unwrap()
            }
            Kind::Listed { from, .. } | Kind::OneListed(from) => match from {
                Listing::Vocabulary(vocabulary) => json!(vocabulary.0[0].0),
                Listing::Choice(_) | Listing::EventTypes => json!(1),
            },
            Kind::Date => json!("2027-03-01"),
            Kind::Moment => json!(1_800_000_000_000_i64),
            Kind::Whole { low, .. } => json!(low),
            Kind::Amount => json!("12.50"),
            Kind::Resources => json!([["Guide", "https://example.org/guide"]]),
            Kind::Tags => json!("birds"),
            Kind::Related { .. } | Kind::Point | Kind::Area | Kind::Special => return None,
        })
    }

    fn lists() -> ChoiceLists {
        ChoiceLists::of(ChoiceList::ALL.iter().map(|list| ChoiceValue {
            list: *list,
            slug: "one".into(),
            name: "One".into(),
            position: 0,
            orrery_id: Some(1),
            deprecated: None,
        }))
    }

    /// Every field the page says the API takes is saved, by the kind it
    /// says. Related fields need the database to read, so are checked by
    /// what they read as.
    #[tokio::test]
    async fn every_field_the_page_lists_is_saved() {
        let lists = lists();
        for field in PROJECT.fields() {
            if field.api == Api::Not
                || field.kind == Kind::Special
                || READ_APART.contains(&field.key)
            {
                continue;
            }
            let read = match sample(field.kind) {
                Some(value) => {
                    let mut notes = Notes::default();
                    field
                        .kind
                        .read(field.key, &value, &lists, &mut notes)
                        .await
                        .unwrap_or_else(|refused| panic!("{}: {refused:?}", field.key))
                        .unwrap_or_else(|| panic!("{} left as it was", field.key))
                }
                None => match field.kind {
                    Kind::Related { .. } => Read::Related(vec![Ulid::new()]),
                    _ => unreachable!("{} has no sample", field.key),
                },
            };
            let (mut proj, mut contacts) = (ProjectAll::default(), FlatContacts::default());
            let before = (format!("{proj:?}"), contacts.clone());
            assert!(
                apply(&mut proj, &mut contacts, field.key, read),
                "{} isn't saved",
                field.key
            );
            assert!(
                (format!("{proj:?}"), contacts) != before,
                "{} changes nothing",
                field.key
            );
        }
    }

    #[test]
    fn only_keys_it_reads_go_unignored() {
        let Value::Object(obj) = json!({
            "key": "k", "goal": "g", "ProjectURL": "https://example.org",
            "gear": "boots", "associated_tools": [1], "colour": "blue",
        }) else {
            unreachable!()
        };
        check!(ignored(&obj) == ["associated_tools", "colour"]);
    }

    #[test]
    fn fixed_answers_mean_hydras_values() {
        check!(meaning(PROJECT_LOCATION_TYPES, Some(Fixed::Word("NEAR"))) == IN_A_RANGE);
        check!(meaning(PROJECT_LOCATION_TYPES, None) == "");
        check!(promotion_time(Some(Fixed::Word("NEVER"))) == ProjectPromotionTime::DoNotPromote);
        for (code, status) in [(0, ProjectStatus::Pending), (5, ProjectStatus::Hidden)] {
            check!(ProjectStatus::from_orrery_code(code) == Some(status));
        }
    }

    #[test]
    fn references_take_their_kind_by_number_or_name() {
        let sent = json!([
            {"label": "Paper", "url": "https://example.org/p", "type": 2},
            {"label": " Post ", "url": "https://example.org/b", "type": "Other media"},
            {"label": "Note", "url": "https://example.org/n"},
        ]);
        let read = references("references", &sent).unwrap();
        check!(read[0].reference_type == ReferenceType::PeerReviewed);
        check!(read[1].reference_type == ReferenceType::OtherMedia);
        check!(read[1].label == "Post");
        check!(read[2].reference_type == ReferenceType::Blog);
    }

    #[test]
    fn references_are_refused_as_orrery_refuses_them() {
        let refused = |value| references("references", &value).unwrap_err().message;
        check!(refused(json!({"label": "x"})) == "references must be a list of objects.");
        check!(
            refused(json!([{"url": "https://example.org"}]))
                == "Each of references needs its label."
        );
        check!(refused(json!([{"label": 7}])) == "Each of references's label must be text.");
        check!(
            refused(json!([{"label": "x", "url": "https://example.org", "type": 8}]))
                == "Each of references's type must be a number from 0 to 7."
        );
        check!(
            refused(json!([{"label": "x", "url": "nowhere"}]))
                == "Each of references needs a whole web address."
        );
        check!(references("references", &json!(null)).unwrap().is_empty());
    }

    #[test]
    fn investigators_need_a_name() {
        let read = investigators(
            "investigators",
            &json!([{"name": "Ada", "affiliation": "UCL"}]),
        )
        .unwrap();
        check!(read[0].name == "Ada");
        check!(investigators("investigators", &json!([{"affiliation": "UCL"}])).is_err());
    }
}
