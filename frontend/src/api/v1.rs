// V1 API endpoints for legacy compat
// Ported from orrery/orrery/api/views/v1.py and participation.py

mod add_event;
mod add_project;

pub use add_event::event_add;
pub use add_project::project_add;

use anyhow::Error;
use common::{
    message::{
        log::ProjectParticipationRecord,
        user::{
            ApiCreateUserRequest, ApiCreateUserResponse, ProfileIdLookupRequest,
            ProfileIdLookupResponse, ProfileIdLookupType, ValidateApiKeyRequest,
            ValidateApiKeyResponse,
        },
    },
    service::{request, send},
    shared::db,
};
use poem::{
    IntoResponse, Response, handler,
    web::{Form, Json, Query},
};
use serde::Deserialize;
use ulid::Ulid;

use super::{check_api_key_permission, origin};
use crate::choice::{ChoiceList, ChoiceValue};
use crate::api::fields::Notes;

#[derive(Debug, Deserialize)]
struct ApiKeyQuery {
    key: Option<String>,
}

// ============================================================================
// GET /api/profile/id
// ============================================================================

#[derive(Debug, Deserialize)]
struct ProfileIdQuery {
    identifier: Option<String>,
    hashed: Option<String>,
}

#[handler]
pub async fn get_profile_id(Query(query): Query<ProfileIdQuery>) -> Result<Response, Error> {
    // orrery lowercases the hashed (hex) identifier before lookup.
    let (identifier, id_type) = if let Some(hashed) = query.hashed.filter(|s| !s.is_empty()) {
        (hashed.to_lowercase(), ProfileIdLookupType::Hashed)
    } else if let Some(identifier) = query.identifier.filter(|s| !s.is_empty()) {
        (identifier, ProfileIdLookupType::Email)
    } else {
        return Ok(Json(serde_json::json!({
            "result": "error",
            "message": "profile identifier missing"
        }))
        .into_response());
    };

    let response: ProfileIdLookupResponse = request(
        "user.profile.lookup",
        ProfileIdLookupRequest {
            identifier,
            identifier_type: id_type,
        },
    )
    .await?;

    // orrery always returns success here (it creates a placeholder profile when
    // the identifier is unknown) with a `known` flag indicating whether a real
    // user is linked. hydra has no userless-profile concept, so when the user
    // is unknown it reports known:false with null profile ids rather than the
    // old error response that callers branching on `known` would mishandle.
    if response.known {
        Ok(Json(serde_json::json!({
            "result": "success",
            "scistarter_profile_id": response.legacy_profile_id,
            "scistarter_profile_id_v2": response.opaque_id,
            "scistarter_profile_ulid": response.user_id,
            "known": true
        }))
        .into_response())
    } else {
        Ok(Json(serde_json::json!({
            "result": "success",
            "scistarter_profile_id": serde_json::Value::Null,
            "scistarter_profile_id_v2": serde_json::Value::Null,
            "scistarter_profile_ulid": "",
            "known": false
        }))
        .into_response())
    }
}

// ============================================================================
// POST /api/user/new
// ============================================================================

#[derive(Debug, Deserialize)]
struct CreateUserForm {
    user_id: Option<String>,
    email: Option<String>,
    handle: Option<String>,
    first_name: Option<String>,
    last_name: Option<String>,
    zip_code: Option<String>,
    project_id: Option<String>,
    user_type: Option<String>,
    password_cyphertext: Option<String>,
    password_cypher: Option<String>,
}

#[handler]
pub async fn create_user(
    Query(query): Query<ApiKeyQuery>,
    Form(form): Form<CreateUserForm>,
) -> Result<Response, Error> {
    // Validate API key
    let api_key = match query.key {
        Some(key) => key,
        None => {
            return Ok(Json(serde_json::json!({
                "error": "API key required"
            }))
            .into_response());
        }
    };

    let validation: ValidateApiKeyResponse = request(
        "user.api_key.validate",
        ValidateApiKeyRequest {
            api_key: api_key.to_string(),
        },
    )
    .await?;

    if !validation.valid {
        return Ok(Json(serde_json::json!({
            "error": "Invalid API key"
        }))
        .into_response());
    }

    let Some(email) = form
        .email
        .clone()
        .or(form.user_id.clone())
        .filter(|e| !e.is_empty())
    else {
        return Ok(Json(serde_json::json!({ "error": "Email is required" })).into_response());
    };

    // Only the "cleartext" password cypher is supported (it returns the
    // cyphertext unchanged), matching orrery's PASSWORD_DECYPHER.
    let password_cypher = form
        .password_cypher
        .clone()
        .unwrap_or_else(|| "cleartext".to_string());
    if password_cypher != "cleartext" {
        return Ok(Json(serde_json::json!({ "error": "Unknown password cypher" })).into_response());
    }

    // Resolve the referring project (by slug or legacy id) to its canonical slug.
    let referer = if let Some(project_id) = form.project_id.clone().filter(|s| !s.is_empty()) {
        let Some(entity_id) = resolve_legacy_project_id(&project_id).await else {
            return Ok(Json(serde_json::json!({
                "error": "project_id should be your project slug or integer identifier"
            }))
            .into_response());
        };
        sqlx::query_scalar!(
            "SELECT slug FROM entities WHERE target = ? AND kind = 'Project' LIMIT 1",
            entity_id
        )
        .fetch_optional(db())
        .await?
        .unwrap_or_default()
    } else {
        String::new()
    };

    let response: ApiCreateUserResponse = request(
        "user.profile.api_create",
        ApiCreateUserRequest {
            email,
            handle: form.handle,
            first_name: form.first_name,
            last_name: form.last_name,
            zipcode: form.zip_code,
            password: form.password_cyphertext,
            origin: Some("API".to_string()),
            referer: Some(referer),
            user_type: Some(form.user_type.unwrap_or_else(|| "0".to_string())),
        },
    )
    .await?;

    let success_msg = if response.already_existed {
        "Account already exists"
    } else {
        "User created"
    };

    Ok(Json(serde_json::json!({
        "success": success_msg,
        "profile_id": response.legacy_profile_id,
        "profile_id_v2": response.opaque_id,
        "user_id": response.user_id
    }))
    .into_response())
}

// ============================================================================
// POST /api/record_event
// ============================================================================

#[derive(Debug, Deserialize)]
struct RecordEventForm {
    profile_id: Option<String>,
    project_id: Option<String>,
    #[serde(rename = "type")]
    event_type: Option<String>,
    #[serde(rename = "where")]
    where_point: Option<String>,
    when: Option<String>,
    origin: Option<String>,
    duration: Option<f64>,
    magnitude: Option<i32>,
    extra: Option<String>,
    count: Option<i32>,
    #[allow(dead_code)]
    testing: Option<String>,
    identifier: Option<String>,
    hashed: Option<String>,
}

/// Truncate to at most 64 KiB by character, matching orrery's `[:64*1024]`.
fn truncate_extra(extra: Option<String>) -> String {
    extra
        .map(|e| e.chars().take(64 * 1024).collect::<String>())
        .unwrap_or_default()
}

/// Recording parameters shared by `record_event` and `record_event_by_email`.
struct RecordCore {
    event_type: Option<String>,
    where_point: Option<String>,
    when: Option<String>,
    origin: i16,
    duration: f64,
    magnitude: i32,
    extra: String,
    repetitions: i32,
    api_key: Option<String>,
}

impl RecordCore {
    /// `endpoint` is the origin of the endpoint the form came to.
    fn from_form(form: &RecordEventForm, endpoint: i16, api_key: Option<String>) -> Self {
        RecordCore {
            event_type: form.event_type.clone(),
            where_point: form.where_point.clone(),
            when: form.when.clone(),
            origin: origin::recorded(form.origin.as_deref(), endpoint),
            duration: form.duration.unwrap_or(0.0),
            magnitude: form.magnitude.unwrap_or(1),
            extra: truncate_extra(form.extra.clone()),
            repetitions: form.count.unwrap_or(1).max(0),
            api_key,
        }
    }
}

/// Record participation for one resolved user across a comma-separated list of
/// legacy project ids, collecting per-project errors/notes like orrery. The
/// `authenticated` flag is set per project, only when the API key may write to
/// that project (orrery uses `project.can_write(key)`).
async fn record_user_events(
    user_id: Ulid,
    project_ids_str: &str,
    core: &RecordCore,
    errors: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> Result<(), Error> {
    let mut seen = std::collections::HashSet::new();
    for project_id_str in project_ids_str.split(',') {
        let project_id_str = project_id_str.trim();
        if project_id_str.is_empty() || !seen.insert(project_id_str.to_string()) {
            continue;
        }

        let Some(entity_id) = resolve_legacy_project_id(project_id_str).await else {
            errors.push("Invalid project id".to_string());
            continue;
        };

        // Incidental events are intentionally not recorded.
        if core.event_type.as_deref() == Some("incidental") {
            notes.push("Not saving incidental event".to_string());
            continue;
        }

        // Authenticated only when the key may write to THIS project.
        let authenticated = match &core.api_key {
            Some(key) => check_api_key_permission(key, &entity_id).await?,
            None => false,
        };

        let record = ProjectParticipationRecord {
            user_id,
            project_id: entity_id.clone(),
            origin: Some(core.origin),
            when: core.when.clone(),
            duration: Some(core.duration),
            where_point: core.where_point.clone(),
            magnitude: Some(core.magnitude),
            authenticated: Some(authenticated),
            extra: Some(core.extra.clone()),
            fidelity: None,
            task_name: core.event_type.clone(),
        };

        for _ in 0..core.repetitions {
            send("log.project_participation_record", record.clone()).await?;
        }
    }
    Ok(())
}

/// Standard success envelope for the record_event endpoints.
fn record_success(errors: Vec<String>, notes: Vec<String>) -> Response {
    Json(serde_json::json!({
        "result": "success",
        "event_id": "deprecated",
        "project_name": "deprecated",
        "errors": errors,
        "notes": notes
    }))
    .into_response()
}

fn record_error(message: &str) -> Response {
    Json(serde_json::json!({ "result": "error", "message": message })).into_response()
}

#[handler]
pub async fn record_event(
    Query(query): Query<ApiKeyQuery>,
    Form(form): Form<RecordEventForm>,
) -> Result<Response, Error> {
    let profile_ids_str = form.profile_id.clone().unwrap_or_default();
    let project_ids_str = form.project_id.clone().unwrap_or_default();

    if profile_ids_str.is_empty() {
        return Ok(record_error("profile_id required"));
    }
    if project_ids_str.is_empty() {
        return Ok(record_error("project_id required"));
    }

    let core = RecordCore::from_form(&form, origin::PROFILE_ID_API, query.key.clone());
    let mut errors = Vec::<String>::new();
    let mut notes = Vec::<String>::new();
    let mut seen = std::collections::HashSet::new();

    for profile_id_str in profile_ids_str.split(',') {
        let profile_id_str = profile_id_str.trim();
        if profile_id_str.is_empty() || !seen.insert(profile_id_str.to_string()) {
            continue;
        }

        // Look up user by legacy profile ID
        let user_lookup: ProfileIdLookupResponse = request(
            "user.profile.lookup",
            ProfileIdLookupRequest {
                identifier: profile_id_str.to_string(),
                identifier_type: ProfileIdLookupType::LegacyProfileId,
            },
        )
        .await?;

        let Some(user_id_str) = user_lookup.user_id else {
            // orrery records against a freshly-created placeholder profile here;
            // hydra participation requires a known user (a ULID), so an unknown
            // profile id is skipped rather than recorded.
            errors.push(format!("Profile {} not found", profile_id_str));
            continue;
        };

        // Respect the user's opt-out of contribution tracking.
        if !user_lookup.track_contributions {
            errors.push("Not recorded, per user request.".to_string());
            continue;
        }

        let user_id: Ulid = user_id_str.parse()?;
        record_user_events(user_id, &project_ids_str, &core, &mut errors, &mut notes).await?;
    }

    Ok(record_success(errors, notes))
}

// ============================================================================
// POST /api/record_event_by_email
// ============================================================================

#[handler]
pub async fn record_event_by_email(
    Query(query): Query<ApiKeyQuery>,
    Form(form): Form<RecordEventForm>,
) -> Result<Response, Error> {
    // Resolve the identifier to a user, then record exactly like record_event.
    // orrery lowercases the hashed value (hex), so we do too.
    let identifier = if let Some(hashed) = form.hashed.clone().filter(|s| !s.is_empty()) {
        Some((hashed.to_lowercase(), ProfileIdLookupType::Hashed))
    } else if let Some(ident) = form.identifier.clone().filter(|s| !s.is_empty()) {
        Some((ident, ProfileIdLookupType::Email))
    } else {
        None
    };

    let Some((ident, id_type)) = identifier else {
        return Ok(Json(serde_json::json!({
            "result": "error",
            "message": "profile identifier missing"
        }))
        .with_status(poem::http::StatusCode::BAD_REQUEST)
        .into_response());
    };

    let user_lookup: ProfileIdLookupResponse = request(
        "user.profile.lookup",
        ProfileIdLookupRequest {
            identifier: ident,
            identifier_type: id_type,
        },
    )
    .await?;

    let Some(user_id_str) = user_lookup.user_id else {
        return Ok(record_error("Not a current SciStarter user"));
    };

    let project_ids_str = form.project_id.clone().unwrap_or_default();
    if project_ids_str.is_empty() {
        return Ok(record_error("project_id required"));
    }

    let mut errors = Vec::<String>::new();
    let mut notes = Vec::<String>::new();

    // Respect the user's opt-out of contribution tracking.
    if !user_lookup.track_contributions {
        errors.push("Not recorded, per user request.".to_string());
        return Ok(record_success(errors, notes));
    }

    let core = RecordCore::from_form(&form, origin::EMAIL_LOOKUP_API, query.key.clone());
    let user_id: Ulid = user_id_str.parse()?;
    record_user_events(user_id, &project_ids_str, &core, &mut errors, &mut notes).await?;

    Ok(record_success(errors, notes))
}

// ============================================================================
// GET /api/project/:project_id
// ============================================================================

#[handler]
pub async fn get_project(
    poem::web::Path(project_id): poem::web::Path<String>,
    Query(query): Query<ApiKeyQuery>,
) -> Result<Response, Error> {
    // Validate API key
    let api_key = match query.key {
        Some(key) => key,
        None => {
            return Ok(Json(serde_json::json!({
                "error": "API key required"
            }))
            .into_response());
        }
    };

    let validation: ValidateApiKeyResponse =
        request("user.api_key.validate", ValidateApiKeyRequest { api_key }).await?;

    if !validation.valid {
        return Ok(Json(serde_json::json!({
            "error": "Invalid API key"
        }))
        .into_response());
    }

    // Look up project by legacy ID
    let entity_id = resolve_legacy_project_id(&project_id).await;
    let Some(entity_id) = entity_id else {
        return Ok(Json(serde_json::json!({
            "error": "Project not found"
        }))
        .into_response());
    };

    // Fetch project data
    let project = sqlx::query!(
        r#"SELECT
            p.name, p.description, p.status, p.difficulty,
            p.guid, p.search_terms,
            p.indoors, p.outdoors,
            p.presenter, p.origin,
            p."begin", p."end",
            p.country,
            p.is_affiliate AS "is_affiliate: bool",
            AsGeoJSON(p.regions) AS "regions_json: Option<String>",
            e.publish AS "publish: bool",
            e.slug AS "slug!"
           FROM projects p
           JOIN entities e ON e.target = p.project_id AND e.kind = 'Project'
           WHERE p.project_id = ?"#,
        entity_id
    )
    .fetch_optional(db())
    .await?;

    let Some(project) = project else {
        return Ok(Json(serde_json::json!({
            "error": "Project not found"
        }))
        .into_response());
    };

    // Fetch tags
    let tags: Vec<String> = sqlx::query_scalar!(
        "SELECT tag FROM project_tags WHERE project_id = ?",
        entity_id
    )
    .fetch_all(db())
    .await?;

    let topics: Vec<serde_json::Value> = ChoiceValue::picked_by(ChoiceList::Topic, &entity_id)
        .await?
        .iter()
        .map(|topic| topic.partner_json("code", "name"))
        .collect();

    let mut result = serde_json::Map::new();
    result.insert("title".into(), serde_json::json!(project.name));
    result.insert("description".into(), serde_json::json!(project.description));
    result.insert("publish".into(), serde_json::json!(project.publish));
    // As orrery gives them, [{code, name}], code being orrery's id for the
    // topic (null for one added in hydra). UN_regions is omitted: hydra has no
    // codes for them.
    result.insert("topics".into(), serde_json::json!(topics));
    result.insert("country".into(), serde_json::json!(project.country));
    result.insert("origin".into(), serde_json::json!(project.origin));
    result.insert(
        "scistarter_affiliate".into(),
        serde_json::json!(project.is_affiliate),
    );
    if let Some(status) = project_status_code_label(&project.status) {
        result.insert("status".into(), status);
    }
    result.insert("indoors".into(), serde_json::json!(project.indoors));
    result.insert("outdoors".into(), serde_json::json!(project.outdoors));
    result.insert("guid".into(), serde_json::json!(project.guid));
    result.insert(
        "search_terms".into(),
        serde_json::json!(project.search_terms),
    );
    if let Some(difficulty) = project_difficulty_code_label(&project.difficulty) {
        result.insert("difficulty".into(), difficulty);
    }
    result.insert("begin_date".into(), serde_json::json!(project.begin));
    result.insert("end_date".into(), serde_json::json!(project.end));
    result.insert("presenter".into(), serde_json::json!(project.presenter));
    result.insert(
        "url".into(),
        serde_json::json!(format!("https://scistarter.org/{}", project.slug)),
    );
    result.insert("tags".into(), serde_json::json!(tags));

    // Region geometry, in orrery's wrapper shape.
    if let Some(geojson) = project.regions_json.flatten() {
        if let Ok(geometry) = serde_json::from_str::<serde_json::Value>(&geojson) {
            result.insert(
                "regions".into(),
                serde_json::json!([{
                    "name": "geometry",
                    "osm_id": serde_json::Value::Null,
                    "legal": serde_json::Value::Null,
                    "geometry": geometry,
                }]),
            );
        }
    }

    Ok(Json(serde_json::Value::Object(result)).into_response())
}

/// A project status as orrery's `[code, label]` pair, by the status's own
/// numbering ([`ProjectStatus::orrery_code`]), or None for one orrery has no
/// code for (Expired), which it omits.
fn project_status_code_label(status: &str) -> Option<serde_json::Value> {
    let status = crate::project::ProjectStatus::ALL
        .into_iter()
        .find(|known| known.label() == status)?;
    Some(serde_json::json!([status.orrery_code()?, status.label()]))
}

/// Map a project difficulty string to orrery's `[code, label]` pair (orrery
/// labels: 1 Easy, 2 medium, 3 Difficult), or None when unrecognized.
fn project_difficulty_code_label(difficulty: &str) -> Option<serde_json::Value> {
    let (code, label) = match difficulty.to_lowercase().as_str() {
        "easy" => (1, "Easy"),
        "medium" => (2, "medium"),
        "difficult" => (3, "Difficult"),
        _ => return None,
    };
    Some(serde_json::json!([code, label]))
}

// ============================================================================
// POST /api/participation/failure
// ============================================================================

#[derive(Debug, Deserialize)]
struct FailureForm {
    error: Option<String>,
}

#[handler]
pub async fn participation_failure(Form(form): Form<FailureForm>) -> Response {
    let error = form.error.unwrap_or_default();
    let error = error.trim();

    // No error text -> nothing to report (matches orrery).
    if error.is_empty() {
        return poem::http::StatusCode::OK.into();
    }

    // Email the report to the operations address (orrery: REPORTING_EMAIL,
    // default info@scistarter.org). Anyone may send one, so the error goes in
    // as a merge value, which the emailer writes into the mail as text, never
    // as markup or as more merge fields. Failure to send must not fail the
    // request.
    let reporting_email =
        std::env::var("REPORTING_EMAIL").unwrap_or_else(|_| "info@scistarter.org".to_string());

    if let Err(e) = common::service::send_email(
        vec![common::message::email::EmailRecipient::Email(
            reporting_email,
        )],
        "Participation error report",
        "<p>{{ERROR}}</p>",
        Vec::<String>::new(),
        Some(vec![("error".to_string(), error.to_string())]),
        None,
    )
    .await
    {
        tracing::warn!("Failed to send participation error report: {}", e);
    }

    poem::http::StatusCode::OK.into()
}

// acts_to_date is handled by crate::csm::acts_to_date_api (reused directly)

// ============================================================================
// POST /api/project/add
// ============================================================================

/// Whether text is an ISO 8601 date, or date and time, as Python's
/// `datetime.fromisoformat` reads them.
fn is_iso_time(text: &str) -> bool {
    text.parse::<jiff::Timestamp>().is_ok()
        || text.parse::<jiff::civil::DateTime>().is_ok()
        || text.parse::<jiff::civil::Date>().is_ok()
}

/// A partner's value for a text field: text as given, a number written out,
/// and null as empty. Anything else is no value for a text field.
fn api_text(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        serde_json::Value::Null => Some(String::new()),
        _ => None,
    }
}

/// Whether a partner's value is true, as Python's `bool()` decides.
fn api_truthy(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Null => false,
        serde_json::Value::Bool(flag) => *flag,
        serde_json::Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        serde_json::Value::String(text) => !text.is_empty(),
        serde_json::Value::Array(items) => !items.is_empty(),
        serde_json::Value::Object(fields) => !fields.is_empty(),
    }
}

/// A partner's `scistarter_id`, as Python's `int()` reads it, or 0 for one
/// that is not a number.
fn api_scistarter_id(value: Option<&serde_json::Value>) -> i64 {
    match value {
        Some(serde_json::Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|n| n.trunc() as i64))
            .unwrap_or(0),
        Some(serde_json::Value::String(text)) => text.trim().parse().unwrap_or(0),
        Some(serde_json::Value::Bool(flag)) => *flag as i64,
        _ => 0,
    }
}

fn api_refusal(status: poem::http::StatusCode, message: &str) -> Response {
    Json(serde_json::json!({
        "result": "error",
        "error": status.as_u16(),
        "message": message,
    }))
    .with_status(status)
    .into_response()
}

/// A refusal of the value a partner sent as `field`, which leaves everything
/// as it was.
fn api_field_refusal(field: &str, message: &str) -> Response {
    let status = poem::http::StatusCode::BAD_REQUEST;
    Json(serde_json::json!({
        "result": "error",
        "error": status.as_u16(),
        "message": message,
        "field": field,
    }))
    .with_status(status)
    .into_response()
}

/// A successful answer, telling also of the keys `ignored` and the values
/// `notes` holds, which weren't saved.
fn answered(mut answer: serde_json::Value, ignored: Vec<String>, notes: Notes) -> Response {
    if !ignored.is_empty() {
        answer["ignored"] = serde_json::json!(ignored);
    }
    if !notes.is_empty() {
        answer["left_out"] = serde_json::json!(notes.left_out);
    }
    Json(answer).into_response()
}

// ============================================================================
// Helpers
// ============================================================================

/// Resolve a legacy project ID (integer) or slug to a project_id ULID string
async fn resolve_legacy_project_id(id_or_slug: &str) -> Option<String> {
    // Try as integer first (legacy ID)
    if let Ok(legacy_id) = id_or_slug.parse::<i64>() {
        let row = sqlx::query_scalar!(
            "SELECT project_id FROM projects WHERE legacy_id = ? LIMIT 1",
            legacy_id
        )
        .fetch_optional(db())
        .await
        .ok()?;

        if let Some(project_id) = row {
            return Some(project_id);
        }
    }

    // Try as slug
    let row = sqlx::query_scalar!(
        "SELECT target FROM entities WHERE slug = ? LIMIT 1",
        id_or_slug
    )
    .fetch_optional(db())
    .await
    .ok()?;

    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;
    use serde_json::json;

    /// Each code goes with its own label: orrery's copy once indexed its
    /// difficulty list by the code, answering Easy as medium.
    #[test]
    fn coded_answers_pair_each_code_with_its_label() {
        check!(project_status_code_label("Pending") == Some(json!([0, "Pending"])));
        check!(project_status_code_label("Hidden") == Some(json!([5, "Hidden"])));
        check!(project_status_code_label("Expired") == None);
        check!(project_difficulty_code_label("Easy") == Some(json!([1, "Easy"])));
        check!(project_difficulty_code_label("Medium") == Some(json!([2, "medium"])));
        check!(project_difficulty_code_label("Difficult") == Some(json!([3, "Difficult"])));
    }

    #[test]
    fn iso_times_are_dates_or_dates_and_times() {
        check!(is_iso_time("2026-10-20T12:30:00Z"));
        check!(is_iso_time("2026-10-20T12:30:00+10:00"));
        check!(is_iso_time("2026-10-20T12:30:00"));
        check!(is_iso_time("2026-10-20"));
        check!(!is_iso_time("20 October 2026"));
        check!(!is_iso_time(""));
    }

    #[test]
    fn truth_is_pythons() {
        check!(!api_truthy(&json!(null)));
        check!(!api_truthy(&json!(0)));
        check!(!api_truthy(&json!("")));
        check!(!api_truthy(&json!([])));
        check!(api_truthy(&json!("no")));
        check!(api_truthy(&json!(2)));
        check!(api_truthy(&json!({"a": 1})));
    }

    #[test]
    fn scistarter_ids_are_read_as_int_reads_them() {
        check!(api_scistarter_id(Some(&json!(42))) == 42);
        check!(api_scistarter_id(Some(&json!(" 42 "))) == 42);
        check!(api_scistarter_id(Some(&json!(42.9))) == 42);
        check!(api_scistarter_id(Some(&json!("forty-two"))) == 0);
        check!(api_scistarter_id(Some(&json!(null))) == 0);
        check!(api_scistarter_id(None) == 0);
    }

    #[test]
    fn text_fields_take_text_numbers_and_null() {
        check!(api_text(&json!("words")) == Some("words".to_string()));
        check!(api_text(&json!(7)) == Some("7".to_string()));
        check!(api_text(&json!(null)) == Some(String::new()));
        check!(api_text(&json!(["words"])) == None);
    }
}
