use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::Error;
use common::{
    insensitivestring::InsensitiveString,
    message::{
        log::PageChange,
        user::{ValidateApiKeyRequest, ValidateApiKeyResponse},
    },
    service::request,
    shared::db,
    timestring::TimeString,
};
use poem::{IntoResponse, Response, handler, http::HeaderMap, web::Json};
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    audience::AgeBands,
    choice::{ChoiceList, ChoiceLists},
    entity::{Entity, EntityKind, EntityTarget},
    event::{EventInstance, all::EventAll},
    page_change::Stored,
    peering::LoadStorePeered,
};

/// A single scanner event. All fields default so that a malformed or partial
/// event fails only its own index (per-event error isolation) rather than the
/// whole batch; required fields are validated explicitly in import_single_event.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct ImportEvent {
    pub name: String,
    pub description: String,
    pub start_datetime: Option<String>,
    pub end_datetime: Option<String>,
    pub image_url: Option<String>,
    pub host_organization: String,
    pub source_url: String,
    pub location: Option<ImportEventLocation>,
    pub tags: Vec<String>,

    /// The names of the event's types, as the event type lists have them, as
    /// [`RENAMED_EVENT_TYPES`] had them, or as [`SUPERSEDED_EVENT_TYPES`]
    /// does, in any case.
    pub event_types: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub enum ImportEventLocation {
    Physical { address: String },
    Online { url: String },
}

/// Event types the scanner may still name that are no longer event types,
/// with the list and the names of the values that took each one's place. A
/// retired audience among them is the age bands it stood for
/// ([`AgeBands::as_meant`]): "Families", every one.
const SUPERSEDED_EVENT_TYPES: &[(&str, ChoiceList, &[&str])] =
    &[("kid-friendly", ChoiceList::Audience, &["Families"])];

/// Event type names the scanner may still send for values that have since
/// been renamed, with the name each has now. Orrery's events import maps
/// the same names (its core 0294, 0301 and 0302 renamed them).
const RENAMED_EVENT_TYPES: &[(&str, &str)] = &[
    ("Museum event", "Museum"),
    ("School event", "School"),
    ("Nature monitoring", "Hands-on Citizen Science"),
    ("BioBlitz", "BioBlitz / Field Event"),
    ("Talk/science cafe", "Lecture / Presentation"),
    ("Training", "Workshop / Training"),
    ("Science festival", "Festival / Community Gathering"),
    ("Do NASA Science Live", "Do NASA Science LIVE!"),
    ("SciStarter Library Network", "Hosted by a Library"),
    (
        "Ambassador",
        "Hosted by a SciStarter Ambassador or Champion",
    ),
];

/// What the scanner's event type names stand for, as orrery reads them: an
/// event type is named as it is called, in any case, in whichever of the
/// lists of event types it is.
#[derive(Debug, Default, PartialEq, Eq)]
struct ScannerChoices {
    /// What the event is to pick from each list the names say anything
    /// about. Naming any event type says what all of them are, so then each
    /// list of event types is here; a list a superseded name stands in is
    /// here too.
    picks: BTreeMap<ChoiceList, BTreeSet<String>>,
}

impl ScannerChoices {
    fn read(lists: &ChoiceLists, names: &[String], event_name: &str) -> ScannerChoices {
        let mut event_types: BTreeMap<ChoiceList, BTreeSet<String>> = BTreeMap::new();
        let mut elsewhere: BTreeMap<ChoiceList, BTreeSet<String>> = BTreeMap::new();

        for name in names {
            // A renamed value is found by its old name until hydra's copy of
            // the lists has the new one, and by its new name after.
            let renamed = RENAMED_EVENT_TYPES
                .iter()
                .find(|(old, _)| same_name(old, name))
                .map(|(_, new)| *new);
            if let Some(value) = ChoiceList::EVENT_TYPES
                .iter()
                .flat_map(|list| lists.get(*list))
                .find(|value| {
                    same_name(&value.name, name)
                        || renamed.is_some_and(|new| same_name(&value.name, new))
                })
            {
                // A retired value (Online, which the event's location says
                // now) is never picked.
                if value.deprecated.is_none() {
                    event_types
                        .entry(value.list)
                        .or_default()
                        .insert(value.slug.clone());
                }
            } else if let Some((_, list, superseding)) = SUPERSEDED_EVENT_TYPES
                .iter()
                .find(|(superseded, _, _)| same_name(superseded, name))
            {
                elsewhere.entry(*list).or_default().extend(
                    lists
                        .get(*list)
                        .iter()
                        .filter(|value| {
                            superseding
                                .iter()
                                .any(|superseding| same_name(&value.name, superseding))
                        })
                        .map(|value| value.slug.clone()),
                );
            } else {
                tracing::warn!("Unknown event_type '{name}' for event '{event_name}'");
            }
        }

        if !event_types.is_empty() {
            for list in ChoiceList::EVENT_TYPES {
                event_types.entry(list).or_default();
            }
        }
        if let Some(ages) = elsewhere.get_mut(&ChoiceList::Audience) {
            *ages = AgeBands::of(lists.get(ChoiceList::Audience))
                .as_meant(ages.iter())
                .into_iter()
                .collect();
        }
        event_types.extend(elsewhere);

        ScannerChoices { picks: event_types }
    }

    /// Make `event` pick what the names stand for. What it picks from a list
    /// the names say nothing about stays as it was.
    fn apply(self, event: &mut EventAll) {
        for (list, slugs) in self.picks {
            match event.picks_mut(list) {
                Some(picks) => *picks = slugs,
                None => tracing::warn!(
                    "Events pick nothing from {list:?}, which supersedes an event type"
                ),
            }
        }
    }
}

/// Whether two event type names name the same thing, which they do whatever
/// their case.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Convert a datetime string to a TimeString.
///
/// Handles both timezone-aware strings (e.g. "2026-03-15T10:00:00-04:00")
/// and naive strings (e.g. "2026-03-15T10:00:00") by treating the latter as UTC.
fn to_timestring(s: &str) -> Result<TimeString, Error> {
    // Try parsing as-is first (handles timezone-aware strings)
    if let Ok(ts) = TimeString::try_from(s.to_string()) {
        return Ok(ts);
    }
    // Fall back: assume UTC
    Ok(TimeString::try_from(format!("{}Z", s))?)
}

#[derive(serde::Serialize)]
struct ImportResponse {
    result: String,
    imported: usize,
    errors: Vec<ImportError>,
}

#[derive(serde::Serialize)]
struct ImportError {
    index: usize,
    message: String,
}

/// A pre-loop error (auth/parse), in orrery's `{result, message}` shape.
fn import_request_error(status: poem::http::StatusCode, message: &str) -> Response {
    Json(serde_json::json!({ "result": "error", "message": message }))
        .with_status(status)
        .into_response()
}

/// POST /api/v2/events/import
///
/// Accepts a JSON array of events from the scanner and imports them. Requires a
/// valid API key (any user — orrery does not require staff). Each event is
/// validated and imported independently so one bad entry doesn't fail the batch.
#[handler]
pub async fn events_import(
    headers: &HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Result<Response, Error> {
    // Bearer token required (401 when missing/malformed, matching orrery).
    let Some(api_key) = extract_bearer_token(headers) else {
        return Ok(import_request_error(
            poem::http::StatusCode::UNAUTHORIZED,
            "Missing or invalid Authorization header",
        ));
    };

    let validation: ValidateApiKeyResponse = request(
        "user.api_key.validate",
        ValidateApiKeyRequest {
            api_key: api_key.to_string(),
        },
    )
    .await?;

    // Any valid key may import (orrery imposes no staff requirement here).
    if !validation.valid {
        return Ok(import_request_error(
            poem::http::StatusCode::FORBIDDEN,
            "Invalid API key",
        ));
    }

    let serde_json::Value::Array(events) = body else {
        return Ok(import_request_error(
            poem::http::StatusCode::BAD_REQUEST,
            "Request body must be a JSON array",
        ));
    };

    let mut imported = 0;
    let mut errors = Vec::new();

    for (i, value) in events.into_iter().enumerate() {
        let result = match serde_json::from_value::<ImportEvent>(value) {
            Ok(event) => import_single_event(event).await,
            Err(e) => Err(anyhow::anyhow!("Invalid event: {}", e)),
        };
        match result {
            Ok(()) => imported += 1,
            Err(e) => errors.push(ImportError {
                index: i,
                message: e.to_string(),
            }),
        }
    }

    Ok(Json(ImportResponse {
        result: "success".into(),
        imported,
        errors,
    })
    .into_response())
}

async fn import_single_event(event: ImportEvent) -> Result<(), Error> {
    if event.name.is_empty() {
        return Err(anyhow::anyhow!("Event name is required"));
    }

    let Some(start_datetime) = event.start_datetime.clone().filter(|s| !s.is_empty()) else {
        return Err(anyhow::anyhow!("start_datetime is required"));
    };

    let begin = to_timestring(&start_datetime)?;

    // Dedup: check for existing event with same name and origin='scanner'
    let existing = sqlx::query!(
        r#"SELECT event_id FROM events WHERE LOWER(name) = LOWER(?) AND origin = 'scanner'"#,
        event.name
    )
    .fetch_all(db())
    .await?;

    let mut event_id = None;
    let begin_str: String = begin.clone().into();

    for row in &existing {
        // Check if any instance has a matching begin time
        let instance = sqlx::query!(
            r#"SELECT 1 as "found: bool" FROM event_instances
               WHERE event_id = ? AND begin = ?
               LIMIT 1"#,
            row.event_id,
            begin_str,
        )
        .fetch_optional(db())
        .await?;

        if instance.is_some() {
            event_id = Some(row.event_id.parse::<Ulid>()?);
            break;
        }
    }

    let ulid = event_id.unwrap_or_else(Ulid::new);
    let before = Stored::of_event(ulid).await;

    // An event met again keeps the time it first arrived, and what it picks
    // from the choice lists unless the scanner names something in its place.
    let earlier = match event_id {
        Some(existing) => EventAll::load(existing).await.ok(),
        None => None,
    };
    let created = earlier
        .as_ref()
        .map_or_else(TimeString::now, |event| event.created.clone());

    // Determine URL and entirely_online
    let (url, entirely_online, address) = match event.location {
        Some(ImportEventLocation::Online { url }) => (url, true, String::new()),
        Some(ImportEventLocation::Physical { address }) => (event.source_url, false, address),
        None => (event.source_url, false, String::new()),
    };

    let end = match event.end_datetime {
        Some(ref s) => to_timestring(s)?,
        None => begin.clone(),
    };

    let tags: HashSet<InsensitiveString> = event
        .tags
        .into_iter()
        .map(InsensitiveString::from)
        .collect();

    let mut event_all = EventAll {
        event_id: ulid,
        created,
        name: event.name.clone(),
        description: event.description,
        origin: "scanner".to_string(),
        presenter: event.host_organization,
        url,
        image: event.image_url.unwrap_or_default(),
        entirely_online,
        address,
        tags,
        instances: vec![EventInstance { begin, end }].into_boxed_slice(),
        // Published as it arrives, so there is nothing for anyone to review.
        reviewed: true,
        ..Default::default()
    };
    if let Some(earlier) = earlier {
        for list in EventAll::LISTS {
            if let (Some(picks), Some(earlier)) = (event_all.picks_mut(list), earlier.picks(list)) {
                picks.clone_from(earlier);
            }
        }
    }
    if !event.event_types.is_empty() {
        ScannerChoices::read(&ChoiceLists::load().await?, &event.event_types, &event.name)
            .apply(&mut event_all);
    }

    // Placed before it's stored, so its peers are given the point.
    event_all.place().await;
    // store() (not save_to_database) so the write is distributed to all peer
    // frontend instances, per the LoadStorePeered contract.
    event_all.store().await?;

    // Ensure entity exists for this event (publish=true)
    if event_id.is_none() {
        // New event — create entity
        let entity =
            Entity::new_by_name(&event.name, EntityKind::Event, EntityTarget::Ulid(ulid)).await?;
        entity.store().await?;
    }

    let after = Stored::of_event(ulid).await;
    let update = if event_id.is_none() {
        PageChange::EventCreate
    } else {
        PageChange::EventEdit
    };
    before
        .log_update(&after, update, None, ulid, "the event scanner")
        .await
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|auth| auth.strip_prefix("Bearer "))
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::choice::ChoiceValue;

    fn value(list: ChoiceList, slug: &str, name: &str) -> ChoiceValue {
        ChoiceValue::sample(list, slug, name, None)
    }

    fn lists() -> ChoiceLists {
        ChoiceLists::of(
            [
                value(ChoiceList::EventFormat, "bioblitz", "BioBlitz"),
                value(ChoiceList::EventProgram, "ambassador", "Ambassador"),
                value(ChoiceList::EventVenue, "library", "library"),
                value(ChoiceList::EventVenue, "museum-event", "Museum"),
            ]
            .into_iter()
            .chain(crate::audience::tests::audience_values()),
        )
    }

    fn slugs(slugs: &[&str]) -> BTreeSet<String> {
        slugs.iter().map(|slug| slug.to_string()).collect()
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn kid_friendly_stands_for_every_age() {
        let mut event = EventAll {
            formats: slugs(&["bioblitz"]),
            venues: slugs(&["library"]),
            audience: slugs(&["ages-18-24"]),
            ..Default::default()
        };

        let read = ScannerChoices::read(&lists(), &names(&["kid-friendly"]), "e");
        read.apply(&mut event);

        check!(event.formats == slugs(&["bioblitz"]));
        check!(event.venues == slugs(&["library"]));
        check!(event.audience == crate::audience::tests::bands().all().into_iter().collect());
    }

    #[test]
    fn a_retired_type_is_never_picked() {
        let mut online = value(ChoiceList::EventFormat, "online", "Online");
        online.deprecated = Some(common::timestring::TimeString::now());
        let lists = ChoiceLists::of([
            value(ChoiceList::EventFormat, "bioblitz", "BioBlitz"),
            online,
        ]);
        let mut event = EventAll::default();

        let read = ScannerChoices::read(&lists, &names(&["BioBlitz", "Online"]), "e");
        read.apply(&mut event);

        check!(event.formats == slugs(&["bioblitz"]));
    }

    #[test]
    fn a_renamed_venue_is_found_by_its_old_name() {
        let mut event = EventAll::default();

        let read = ScannerChoices::read(&lists(), &names(&["museum event"]), "e");
        read.apply(&mut event);

        check!(event.venues == slugs(&["museum-event"]));
    }

    #[test]
    fn a_renamed_venue_is_found_by_its_old_name_before_the_copy_renames_it() {
        let lists = ChoiceLists::of([value(
            ChoiceList::EventVenue,
            "school-event",
            "School event",
        )]);
        let mut event = EventAll::default();

        let read = ScannerChoices::read(&lists, &names(&["School event"]), "e");
        read.apply(&mut event);

        check!(event.venues == slugs(&["school-event"]));
    }

    /// Darlene's names for the formats (orrery core 0301), which the scanner
    /// doesn't know yet.
    #[test]
    fn a_format_renamed_to_darlenes_label_is_found_by_its_old_name() {
        let lists = ChoiceLists::of([
            value(
                ChoiceList::EventFormat,
                "bioblitz",
                "BioBlitz / Field Event",
            ),
            value(
                ChoiceList::EventFormat,
                "talk-science-cafe",
                "Lecture / Presentation",
            ),
        ]);
        let mut event = EventAll::default();

        let read = ScannerChoices::read(&lists, &names(&["bioblitz", "Talk/Science Cafe"]), "e");
        read.apply(&mut event);

        check!(event.formats == slugs(&["bioblitz", "talk-science-cafe"]));
    }

    #[test]
    fn a_program_renamed_to_darlenes_label_is_found_by_its_old_name() {
        let lists = ChoiceLists::of([
            value(
                ChoiceList::EventProgram,
                "do-nasa-science-live",
                "Do NASA Science LIVE!",
            ),
            value(
                ChoiceList::EventProgram,
                "scistarter-library-network",
                "Hosted by a Library",
            ),
            value(
                ChoiceList::EventProgram,
                "ambassador",
                "Hosted by a SciStarter Ambassador or Champion",
            ),
        ]);
        let mut event = EventAll::default();

        let read = ScannerChoices::read(
            &lists,
            &names(&[
                "Do NASA Science Live",
                "scistarter library network",
                "Ambassador",
            ]),
            "e",
        );
        read.apply(&mut event);

        check!(
            event.programs
                == slugs(&[
                    "ambassador",
                    "do-nasa-science-live",
                    "scistarter-library-network"
                ])
        );
    }

    #[test]
    fn naming_any_event_type_says_what_all_of_them_are() {
        let mut event = EventAll {
            formats: slugs(&["bioblitz"]),
            venues: slugs(&["library"]),
            ..Default::default()
        };

        let read = ScannerChoices::read(&lists(), &names(&["Ambassador", "library"]), "e");
        read.apply(&mut event);

        // As orrery replaces an event's types whenever a name matches one.
        check!(event.formats.is_empty());
        check!(event.programs == slugs(&["ambassador"]));
        check!(event.venues == slugs(&["library"]));
    }

    #[test]
    fn names_that_name_nothing_leave_the_picks_alone() {
        let mut event = EventAll {
            venues: slugs(&["library"]),
            audience: slugs(&["adults"]),
            ..Default::default()
        };

        let read = ScannerChoices::read(&lists(), &names(&["Gardening", "kid friendly"]), "e");
        check!(read == ScannerChoices::default());
        read.apply(&mut event);

        check!(event.venues == slugs(&["library"]));
        check!(event.audience == slugs(&["adults"]));
    }

    #[test]
    fn names_match_whatever_their_case() {
        let mut event = EventAll {
            venues: slugs(&["library"]),
            audience: slugs(&["ages-18-24"]),
            ..Default::default()
        };

        let read = ScannerChoices::read(&lists(), &names(&["bioblitz", "KID-FRIENDLY"]), "e");
        read.apply(&mut event);

        check!(event.formats == slugs(&["bioblitz"]));
        check!(event.venues.is_empty());
        check!(event.audience == crate::audience::tests::bands().all().into_iter().collect());
    }
}
