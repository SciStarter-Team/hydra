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
    api::fields::{Fixed, Kind, Notes, Read, Refused, unwrap},
    audience::{AgeBands, SentAudience},
    choice::{ChoiceList, ChoiceLists, OrreryValue},
    contact::FlatContacts,
    page_change::Stored,
    peering::LoadStorePeered,
    project::{
        ProjectStatus,
        all::{ProjectAll, persist_new_project},
        field_source::FieldSource,
        investigator::ProjectInvestigator,
        location::{ANYWHERE, AT_AN_ADDRESS, IN_A_RANGE},
        possible_duplicate::note_possible_duplicates,
        record::{apply, investigators, is_contact, references, resolve_accounts},
        reference::ProjectReference,
        where_and_how::{self, Said},
    },
    schema::fields::PROJECT,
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

/// The names the retired activity "Exclusively virtual"
/// ([`OrreryValue::EXCLUSIVELY_VIRTUAL`]) has had, in lower case.
const ACTIVITY_VIRTUAL_NAMES: [&str; 2] = ["exclusively virtual", "exclusively online"];

/// Whether an activity sent as `item` names the retired "Exclusively
/// virtual": by orrery's id for it, or by its name or former name, in any
/// case.
fn is_activity_virtual(item: &Value) -> bool {
    let id = OrreryValue::EXCLUSIVELY_VIRTUAL.id;
    match unwrap(item) {
        Value::Number(number) => number.as_i64() == Some(id),
        Value::String(text) => {
            let text = text.trim();
            text == id.to_string()
                || ACTIVITY_VIRTUAL_NAMES
                    .iter()
                    .any(|name| text.eq_ignore_ascii_case(name))
        }
        _ => false,
    }
}

/// Read the retired activity "Exclusively virtual" in `obj` as what it now
/// is, the project's own Virtual, as orrery's `translate_activity_virtual`
/// reads it: it's taken out of `activities`, which is left unsent if
/// nothing else is in it, and makes `entirely_online` true unless the
/// request sends that itself.
fn translate_activity_virtual(obj: &mut Map<String, Value>) {
    let Some(sent) = obj.get("activities").map(unwrap) else {
        return;
    };
    let items = match sent {
        Value::Array(items) => items.clone(),
        single => vec![single.clone()],
    };
    if !items.iter().any(is_activity_virtual) {
        return;
    }
    let kept: Vec<Value> = items
        .into_iter()
        .filter(|item| !is_activity_virtual(item))
        .collect();
    if kept.is_empty() {
        obj.remove("activities");
    } else {
        obj.insert("activities".to_owned(), Value::Array(kept));
    }
    obj.entry("entirely_online").or_insert(Value::Bool(true));
}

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
    /// Whether `key` was sent, and read.
    fn sends(&self, key: &str) -> bool {
        self.fields.iter().any(|(sent, _)| *sent == key)
    }

    fn take(&mut self, key: &str) -> Option<Read> {
        let at = self.fields.iter().position(|(sent, _)| *sent == key)?;
        Some(self.fields.remove(at).1)
    }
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
    translate_activity_virtual(&mut obj);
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
    // What it said of where and how people take part, which the record's
    // changes to one side bring the other into agreement with.
    let said_before = if is_new {
        Said::default()
    } else {
        Said::of(&proj, where_and_how::at_home_slug(&lists))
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

    let sent_audience = SentAudience {
        specific: sent.sends("specific_audience"),
        groups: sent.sends("audience_groups"),
        details: sent.sends("limited_to"),
    };
    for (key, read) in std::mem::take(&mut sent.fields) {
        contacts_sent |= is_contact(key);
        let applied = apply(&mut proj, &mut contacts, key, read);
        debug_assert!(applied, "{key} is applied");
    }
    let mut audience = proj.saved_audience();
    audience.settle_sent(
        sent_audience,
        is_new,
        &AgeBands::of(lists.get(ChoiceList::Audience)),
    );
    proj.set_audience(audience);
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

    // Where and how people take part, and the older fields that say part of
    // it, are brought into agreement, whichever the record changed.
    where_and_how::reconcile(&mut proj, &said_before, where_and_how::at_home_slug(&lists)).await?;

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

    // A project new to this catalog may be one SciStarter already lists,
    // sent by another catalog or added by hand; staff decide before it's
    // published.
    if is_new {
        note_possible_duplicates(project_id).await?;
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
            Kind::Account(account) => json!(account.example()),
            Kind::Email => json!("a@example.org"),
            Kind::Flag => json!(true),
            // The last, which is never what a new project holds.
            Kind::Fixed(answers) | Kind::Coded { answers, .. } => {
                serde_json::from_str(&answers[answers.len() - 1].0.json()).unwrap()
            }
            Kind::FixedMany(answers) => {
                json!([
                    serde_json::from_str::<Value>(&answers[answers.len() - 1].0.json()).unwrap()
                ])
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
            Kind::Related { .. } | Kind::Point | Kind::Area | Kind::Countries | Kind::Special => {
                return None;
            }
        })
    }

    fn lists() -> ChoiceLists {
        ChoiceLists::of(
            ChoiceList::ALL
                .iter()
                .map(|list| ChoiceValue::sample(*list, "one", "One", Some(1))),
        )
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
                    Kind::Countries => Read::Countries(vec!["CA".to_string()]),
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

    /// The retired activity "Exclusively virtual", however it's named, is
    /// the project's Virtual, unless the request says otherwise.
    #[test]
    fn the_retired_virtual_activity_makes_a_project_virtual() {
        let translated = |sent: Value| {
            let Value::Object(mut obj) = sent else {
                unreachable!()
            };
            translate_activity_virtual(&mut obj);
            obj
        };

        for named in [
            json!(34),
            json!("34"),
            json!(" Exclusively Virtual "),
            json!("exclusively online"),
            json!({"value": 34}),
        ] {
            let obj = translated(json!({"activities": [named.clone(), 40]}));
            check!(obj["activities"] == json!([40]), "{named}");
            check!(obj["entirely_online"] == json!(true), "{named}");
        }

        let obj = translated(json!({"activities": {"value": ["34"]}}));
        check!(!obj.contains_key("activities"));
        check!(obj["entirely_online"] == json!(true));

        let obj = translated(json!({"activities": 34, "entirely_online": false}));
        check!(!obj.contains_key("activities"));
        check!(obj["entirely_online"] == json!(false));

        let obj = translated(json!({"activities": [40, 34.0, true]}));
        check!(obj["activities"] == json!([40, 34.0, true]));
        check!(!obj.contains_key("entirely_online"));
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
}
