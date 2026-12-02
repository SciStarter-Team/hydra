use poem::{
    IntoResponse, Response, handler,
    session::Session,
    web::{Html, Query, Redirect},
};
use sailfish::TemplateOnce;
use serde::{Deserialize, Serialize};

use common::{
    message::location::{GeocodeReverseRequest, GeocodeReverseResponse},
    message::user::BasicInfo,
    shared::db,
};

use crate::{
    component::{
        Component, Head, StandardLayout,
        image_field::{ImageLayout, ImageUploadResult},
    },
    exchange::SubmissionExchange,
    middleware::authorization::Authenticated,
};

// ---------------------------------------------------------------------------
// Chooser landing page
// ---------------------------------------------------------------------------

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_chooser.stpl.html")]
struct AddChooserPage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<AddChooserContent> as Component>::Prepared,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_chooser_content.stpl.html")]
struct AddChooserContent {
    logged_in: bool,
}

/// Landing page for the contribute flow: lets a visitor choose whether
/// to add a project or an event. The submission forms themselves live
/// at `/add/project` and `/add/event` and require authentication.
#[handler]
#[tracing::instrument]
pub async fn add_chooser_page(
    Authenticated(user_info): Authenticated,
    session: &Session,
    Query(query): Query<AddQuery>,
) -> Result<Response, anyhow::Error> {
    // The chooser only passes the exchange on to the form picked from it.
    session_exchange(session, &query).await?;

    let layout = StandardLayout::new(
        "/add",
        AddChooserContent {
            logged_in: user_info.is_some(),
        },
    )
    .prepare(user_info.clone())
    .await?;

    AddChooserPage {
        head: Head::default().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

// ---------------------------------------------------------------------------
// Shared add-form components (used by both the event form and the project form)
// ---------------------------------------------------------------------------

/// The tag-pill widget with HTMX autocomplete, backed by `js/tags-input.js`.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/tag_input.stpl.html")]
pub(crate) struct TagInput {
    pub(crate) value: String,
    /// What the tags are for, under the field.
    pub(crate) help: &'static str,
}

impl TagInput {
    /// What a project's tags are for, as orrery's project form says it.
    pub(crate) const PROJECT_HELP: &'static str = "Add keywords that help people find your project, such as birds, water quality, or astronomy. Press Enter or type a comma after each one. They're shown on your project's page.";
    /// What an event's tags are for, as orrery's event form says it.
    pub(crate) const EVENT_HELP: &'static str = "Add keywords that help people find your event, such as birds, stargazing, or water quality. Press Enter or type a comma after each one.";
}

// ---------------------------------------------------------------------------
// Shared: the exchange a submission is made through
// ---------------------------------------------------------------------------

/// The query an add page can be opened with.
#[derive(Debug, Default, Deserialize)]
pub struct AddQuery {
    /// The `path_id` of the exchange the submission is made through, which
    /// is how an exchange's "Add a Project" and "Add an Event" links open
    /// these pages. Present but empty, it stops submitting through one.
    exchange: Option<String>,
}

impl AddQuery {
    /// Where to send someone who must log in first, so they come back to
    /// the same form for the same exchange.
    pub(crate) fn login_redirect(&self, path: &str) -> Redirect {
        let next = match self.exchange.as_deref() {
            Some(exchange) => format!("{path}?exchange={}", urlencoding::encode(exchange)),
            None => path.to_string(),
        };
        Redirect::see_other(format!("/login?next={}", urlencoding::encode(&next)))
    }
}

/// The session key holding the `path_id` of the exchange this visitor's
/// submissions go through.
const SESSION_EXCHANGE: &str = "submission_exchange";

/// How long the exchange is remembered once no add page has used it. A
/// session lasts months, and someone who once followed an exchange's link
/// does not mean everything they add afterwards to go to it.
const SESSION_EXCHANGE_IDLE: jiff::SignedDuration = jiff::SignedDuration::from_hours(4);

/// The exchange remembered in the session, and when an add page last used
/// it.
#[derive(Debug, Serialize, Deserialize)]
struct RememberedExchange {
    path_id: String,
    used: jiff::Timestamp,
}

impl RememberedExchange {
    /// Whether it has gone unused long enough at `now` to be forgotten.
    fn lapsed(&self, now: jiff::Timestamp) -> bool {
        now.duration_since(self.used) > SESSION_EXCHANGE_IDLE
    }
}

/// The exchange this visitor's submissions go through.
///
/// An add page opened with `?exchange=` remembers it in the session, so
/// that a project or event started later from the site's own "add" links
/// still goes to that exchange; an empty `?exchange=` clears it. Each add
/// page that uses it keeps it for another [`SESSION_EXCHANGE_IDLE`], and
/// after that long unused it is forgotten, as is one that names no
/// exchange.
pub(crate) async fn session_exchange(
    session: &Session,
    query: &AddQuery,
) -> Result<Option<SubmissionExchange>, anyhow::Error> {
    let now = jiff::Timestamp::now();

    let path_id = match query.exchange.as_deref().map(str::trim) {
        Some("") => None,
        Some(path_id) => Some(path_id.to_string()),
        None => session
            .get::<RememberedExchange>(SESSION_EXCHANGE)
            .filter(|remembered| !remembered.lapsed(now))
            .map(|remembered| remembered.path_id),
    };

    let exchange = match &path_id {
        Some(path_id) => SubmissionExchange::find(path_id).await?,
        None => None,
    };

    match (path_id, &exchange) {
        (Some(path_id), Some(_)) => {
            session.set(SESSION_EXCHANGE, RememberedExchange { path_id, used: now })
        }
        _ => session.remove(SESSION_EXCHANGE),
    }

    Ok(exchange)
}

/// Whether what `user` submits through `exchange` is published as it
/// arrives. Nothing is without an exchange, or before anyone has signed in.
pub(crate) async fn published_on_arrival(
    exchange: Option<&SubmissionExchange>,
    user: Option<&BasicInfo>,
) -> Result<bool, anyhow::Error> {
    match (exchange, user) {
        (Some(exchange), Some(user)) => exchange.publishes_for(user).await,
        _ => Ok(false),
    }
}

/// The notice under an add form's heading naming the exchange the
/// submission goes through, and the form's field carrying it. Answering
/// the notice's link replaces it, and the field out of band, with an empty
/// one.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_exchange_notice.stpl.html")]
pub struct ExchangeNotice<'a> {
    pub exchange: Option<&'a SubmissionExchange>,
    /// Whether the exchange publishes what this visitor adds as it arrives,
    /// as [`SubmissionExchange::publishes_for`] decides.
    pub publishes: bool,
    /// What is being added: "project" or "event".
    pub noun: &'a str,
    /// The form's own path, which the link falls back to without htmx.
    pub path: &'a str,
    /// Whether this is the reply to the link, which also clears the field.
    pub oob: bool,
}

/// POST `/add/exchange/clear` — stop submitting through an exchange, in
/// answer to the link in [`ExchangeNotice`].
#[handler]
pub async fn add_exchange_clear(session: &Session) -> Result<Response, anyhow::Error> {
    session.remove(SESSION_EXCHANGE);

    let html = ExchangeNotice {
        exchange: None,
        publishes: false,
        noun: "",
        path: "",
        oob: true,
    }
    .render_once()?;

    Ok(Html(html).into_response())
}

fn html_fragment(body: String) -> Response {
    Response::builder().content_type("text/html").body(body)
}

// ---------------------------------------------------------------------------
// Shared: tag autocomplete, image upload and place search
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct TagSearchQuery {
    #[serde(default)]
    q: String,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_tag_suggestions.stpl.html")]
struct TagSuggestions {
    tags: Vec<String>,
    /// Whether there was a query to answer; an emptied input clears the
    /// status line rather than reporting no matches.
    searched: bool,
}

/// GET `/add/tag-search?q=` — suggest existing tags (across both projects and
/// events) to reduce duplication. Shared by both add forms.
#[handler]
#[tracing::instrument]
pub async fn add_tag_search(
    Query(query): Query<TagSearchQuery>,
) -> Result<Response, anyhow::Error> {
    let q = query.q.trim();
    if q.is_empty() {
        let none = TagSuggestions {
            tags: Vec::new(),
            searched: false,
        };
        return Ok(html_fragment(none.render_once()?));
    }

    let pattern = format!("%{q}%");
    let tags = sqlx::query_scalar!(
        r#"SELECT DISTINCT tag AS "tag!" FROM (
               SELECT tag FROM event_tags
               UNION
               SELECT tag FROM project_tags
           ) WHERE tag LIKE ? ORDER BY tag"#,
        pattern
    )
    .fetch_all(db())
    .await?
    .into_iter()
    // Staff's own tags are never offered, as orrery never offers them.
    .filter(|tag| !crate::tag::is_hidden(tag))
    .take(10)
    .collect();

    Ok(html_fragment(
        TagSuggestions {
            tags,
            searched: true,
        }
        .render_once()?,
    ))
}

/// POST `/add/upload-image` — store an uploaded image (untracked) and return
/// out-of-band updates setting the shared image URL field + preview. Shared by
/// both add forms.
#[handler]
#[tracing::instrument(skip(multipart))]
pub async fn add_upload_image(
    Authenticated(user_info): Authenticated,
    mut multipart: poem::web::Multipart,
) -> Result<Response, anyhow::Error> {
    let user = user_info.ok_or_else(|| anyhow::anyhow!("Authentication required"))?;

    // The upload control sends its field's layout alongside the file (the
    // enclosing form's other values come along too, and are ignored), so the
    // answer can render the URL input the way that layout does.
    let mut layout = ImageLayout::default();
    let mut url = None;

    while let Some(field) = multipart.next_field().await? {
        match field.name() {
            Some("image_layout") => {
                layout = field.text().await?.parse()?;
            }
            Some("file") if url.is_none() => {
                let stored = crate::upload::store_untracked(
                    field,
                    Some(user.user_id),
                    crate::upload::kind::Wanted::Image,
                )
                .await;
                match stored {
                    Ok(stored) => url = Some(stored),
                    Err(err) => match crate::upload::kind::Refused::of(&err) {
                        // The upload control's status line says why.
                        Some(reason) => {
                            return Ok(html_fragment(format!(
                                r#"<span class="text-alert">{}</span>"#,
                                crate::component::html_escape(reason)
                            )));
                        }
                        None => return Err(err),
                    },
                }
            }
            _ => {}
        }
    }

    let url = url.ok_or_else(|| anyhow::anyhow!("No file provided"))?;
    Ok(html_fragment(
        ImageUploadResult { url, layout }.render_once()?,
    ))
}

#[derive(Debug, Deserialize)]
struct RegionLookupQuery {
    #[serde(default)]
    q: String,
}

/// GET `/add/region-lookup?q=` — resolve a place name (city / state / country)
/// to a simplified boundary polygon via OpenStreetMap Nominatim, for the region
/// editor's "look up a place" mode. Returns the GeoJSON geometry, or `{}` when
/// there's no match. Shared by both add forms (region editor).
#[handler]
#[tracing::instrument]
pub async fn add_region_lookup(
    Authenticated(user_info): Authenticated,
    Query(query): Query<RegionLookupQuery>,
) -> Result<Response, anyhow::Error> {
    if user_info.is_none() {
        return Ok(Response::builder()
            .status(poem::http::StatusCode::UNAUTHORIZED)
            .finish());
    }

    let q = query.q.trim();
    if q.is_empty() {
        return Ok(Response::builder()
            .content_type("application/json")
            .body("{}"));
    }

    // Nominatim returns the administrative boundary polygon when
    // `polygon_geojson=1`; `polygon_threshold` applies Douglas-Peucker
    // simplification (in degrees) so the result is a manageable shape.
    let results: Vec<serde_json::Value> = reqwest::Client::new()
        .get("https://nominatim.openstreetmap.org/search")
        .query(&[
            ("q", q),
            ("format", "jsonv2"),
            ("polygon_geojson", "1"),
            ("polygon_threshold", "0.01"),
            ("limit", "1"),
        ])
        .header("User-Agent", "SciStarter/1.0 (+https://scistarter.org)")
        .header("Accept-Language", "en")
        .send()
        .await?
        .json()
        .await?;

    let geometry = results
        .into_iter()
        .next()
        .and_then(|r| r.get("geojson").cloned())
        .filter(|g| g.get("coordinates").is_some());

    let body = match geometry {
        Some(g) => serde_json::to_string(&g)?,
        None => "{}".to_string(),
    };

    Ok(Response::builder()
        .content_type("application/json")
        .body(body))
}

#[derive(Debug, Deserialize)]
struct PlaceSearchQuery {
    #[serde(default)]
    q: String,
}

/// One suggestion returned by `/add/place-search`: a display label plus the
/// structured address components the location picker copies into the form.
#[derive(Debug, Serialize)]
struct PlaceSuggestion {
    /// The suggestion's primary line (place or venue name).
    name: String,
    /// A short label for what the place is ("City", "County", "Museum") —
    /// often the only thing telling same-named suggestions apart. May be
    /// empty. Display-only: the picker shows it but never stores it.
    kind: String,
    /// The secondary line: the locality context ("Beach Haven West, NJ, USA").
    context: String,
    /// The IANA time zone at the place's coordinates (empty when unknown).
    /// Used to default the event form's time-zone selects on pick — a venue
    /// pinpoints its zone, unlike a drawn region, which may span several and
    /// deliberately gets no inference.
    timezone: String,
    /// Venue name for the form's `location_name` (empty for a plain locality).
    location_name: String,
    address: String,
    city: String,
    state: String,
    zip: String,
    country: String,
    latitude: f64,
    longitude: f64,
}

/// GET `/add/place-search?q=` — type-ahead place and address search for the
/// location picker, via the Photon geocoder (OSM data; Photon permits
/// autocomplete-style traffic, which Nominatim's usage policy does not).
/// Returns a JSON array of `PlaceSuggestion`s. Shared by both add forms.
#[handler]
#[tracing::instrument]
pub async fn add_place_search(
    Authenticated(user_info): Authenticated,
    Query(query): Query<PlaceSearchQuery>,
) -> Result<Response, anyhow::Error> {
    if user_info.is_none() {
        return Ok(Response::builder()
            .status(poem::http::StatusCode::UNAUTHORIZED)
            .finish());
    }

    let q = query.q.trim();
    if q.len() < 3 {
        return Ok(Response::builder()
            .content_type("application/json")
            .body("[]"));
    }

    // Over-fetch: OSM often carries same-named entries (a city and its
    // county, a node and its relation) that render identically and are
    // deduplicated, so ask for more than we intend to show.
    let suggestions = photon("api", &[("q", q), ("limit", "10"), ("lang", "en")]).await?;

    Ok(Response::builder()
        .content_type("application/json")
        .body(serde_json::to_string(&suggestions)?))
}

/// GET `/add/places-near?lat=&lon=` — the places nearest the visitor, for
/// the location picker's "use my location" button: at most five, within a
/// kilometer, nearest first, as `/add/place-search` lists the places it
/// finds.
#[handler]
#[tracing::instrument]
pub async fn add_places_near(
    Authenticated(user_info): Authenticated,
    Query(point): Query<PointQuery>,
) -> Result<Response, anyhow::Error> {
    if user_info.is_none() {
        return Ok(Response::builder()
            .status(poem::http::StatusCode::UNAUTHORIZED)
            .finish());
    }

    if !point.on_earth() {
        return Ok(Response::builder()
            .status(poem::http::StatusCode::BAD_REQUEST)
            .finish());
    }

    let (lat, lon) = (point.lat.to_string(), point.lon.to_string());
    let suggestions = photon(
        "reverse",
        &[
            ("lat", lat.as_str()),
            ("lon", lon.as_str()),
            ("limit", "10"),
            ("radius", "1"),
            ("lang", "en"),
        ],
    )
    .await?;

    Ok(Response::builder()
        .content_type("application/json")
        .body(serde_json::to_string(&suggestions)?))
}

/// The suggestions a Photon endpoint (`api`, the search, or `reverse`)
/// answers `params` with: both answer in the same GeoJSON.
async fn photon(
    endpoint: &str,
    params: &[(&str, &str)],
) -> Result<Vec<PlaceSuggestion>, anyhow::Error> {
    let response: serde_json::Value = reqwest::Client::new()
        .get(format!("https://photon.komoot.io/{endpoint}"))
        .query(params)
        .header("User-Agent", "SciStarter/1.0 (+https://scistarter.org)")
        .send()
        .await?
        .json()
        .await?;

    Ok(distinct_suggestions(
        response
            .get("features")
            .and_then(|f| f.as_array())
            .map(|features| features.iter().filter_map(photon_suggestion).collect())
            .unwrap_or_default(),
    ))
}

/// The first five of `suggestions` a visitor could tell apart: those that
/// differ in name, kind or context. Photon ranks better matches, and nearer
/// places, first, so the first of each is kept.
fn distinct_suggestions(mut suggestions: Vec<PlaceSuggestion>) -> Vec<PlaceSuggestion> {
    let mut seen = std::collections::HashSet::new();
    suggestions.retain(|s| seen.insert((s.name.clone(), s.kind.clone(), s.context.clone())));
    suggestions.truncate(5);
    suggestions
}

/// A short human label for what kind of place a Photon feature is, from its
/// OSM tag value ("city" -> "City", "place_of_worship" -> "Place of worship").
/// Values that don't describe anything ("yes") map to an empty label.
fn photon_kind(osm_value: &str) -> String {
    match osm_value {
        "yes" | "unclassified" => String::new(),
        "administrative" => "Area".to_string(),
        "neighbourhood" => "Neighborhood".to_string(),
        other => {
            let words = other.replace('_', " ");
            let mut chars = words.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// A point, as a browser's geolocation or a picked place gives it.
#[derive(Debug, Deserialize)]
struct PointQuery {
    lat: f64,
    lon: f64,
}

impl PointQuery {
    fn on_earth(&self) -> bool {
        (-90.0..=90.0).contains(&self.lat) && (-180.0..=180.0).contains(&self.lon)
    }
}

/// GET `/add/zip-lookup?lat=&lon=` — resolve coordinates to a postal code via
/// the `user.geocode.reverse` service (OpenCage, cached), which knows
/// postcodes the OSM feature Photon matched may lack. Called once per picked
/// place-search suggestion and only when the suggestion itself carried no
/// postcode. Returns `{"zip": "..."}`, with an empty string when none was
/// found.
#[handler]
#[tracing::instrument]
pub async fn add_zip_lookup(
    Authenticated(user_info): Authenticated,
    Query(query): Query<PointQuery>,
) -> Result<Response, anyhow::Error> {
    if user_info.is_none() {
        return Ok(Response::builder()
            .status(poem::http::StatusCode::UNAUTHORIZED)
            .finish());
    }

    if !query.on_earth() {
        return Ok(Response::builder()
            .status(poem::http::StatusCode::BAD_REQUEST)
            .finish());
    }

    let response: GeocodeReverseResponse = common::service::request(
        "user.geocode.reverse",
        GeocodeReverseRequest {
            latitude: query.lat,
            longitude: query.lon,
        },
    )
    .await?;

    Ok(Response::builder()
        .content_type("application/json")
        .body(serde_json::to_string(
            &serde_json::json!({ "zip": response.postcode }),
        )?))
}

/// Convert one Photon GeoJSON feature into a `PlaceSuggestion`, sorting the
/// feature's name into the right address component: venues keep it as the
/// venue name, while a bare locality result (a city, state, or country) files
/// it under the component it names.
fn photon_suggestion(feature: &serde_json::Value) -> Option<PlaceSuggestion> {
    let props = feature.get("properties")?;
    let prop = |key: &str| {
        props
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    let coordinates = feature.get("geometry")?.get("coordinates")?.as_array()?;
    let longitude = coordinates.first()?.as_f64()?;
    let latitude = coordinates.get(1)?.as_f64()?;

    let mut address = prop("street");
    let housenumber = prop("housenumber");
    if !housenumber.is_empty() {
        address = if address.is_empty() {
            housenumber
        } else {
            format!("{housenumber} {address}")
        };
    }

    // Most buildings in OSM have no name, so a search for an ordinary street
    // address matches only unnamed features. Such a feature is offered by its
    // address; one with neither a name nor an address has nothing to show.
    let named = !prop("name").is_empty();
    let name = if named { prop("name") } else { address.clone() };
    if name.is_empty() {
        return None;
    }

    let mut city = [
        prop("city"),
        prop("town"),
        prop("village"),
        prop("district"),
    ]
    .into_iter()
    .find(|c| !c.is_empty())
    .unwrap_or_default();
    let mut state = prop("state");
    let mut country = prop("country");
    let zip = prop("postcode");

    let osm_key = prop("osm_key");
    let osm_value = prop("osm_value");
    // An address is not a venue, so it leaves the venue name empty.
    let mut location_name = if named { name.clone() } else { String::new() };
    if named && (osm_key == "place" || osm_key == "boundary") {
        // A locality, not a venue: the name belongs in an address component.
        // When the component it names is already filled (e.g. a neighborhood
        // inside a known city), keep it as the place name instead.
        location_name = String::new();
        match osm_value.as_str() {
            "state" | "region" | "province" if state.is_empty() => state = name.clone(),
            "country" if country.is_empty() => country = name.clone(),
            _ if city.is_empty() => city = name.clone(),
            _ => location_name = name.clone(),
        }
    }

    let context = [&city, &state, &country]
        .into_iter()
        .filter(|part| !part.is_empty() && **part != name)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");

    let kind = if named {
        photon_kind(&osm_value)
    } else {
        "Address".to_string()
    };

    Some(PlaceSuggestion {
        name,
        kind,
        context,
        timezone: crate::event::zone::name_at(latitude, longitude),
        location_name,
        address,
        city,
        state,
        zip,
        country,
        latitude,
        longitude,
    })
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use ulid::Ulid;

    use super::*;
    use crate::{
        choice::{ChoiceList, ChoiceValue},
        component::{floating_field::FormError, location_picker::LocationPicker},
    };

    #[test]
    fn an_unnamed_building_is_offered_by_its_address() {
        let house = serde_json::json!({
            "geometry": { "coordinates": [-122.31, 37.91] },
            "properties": {
                "osm_key": "place",
                "osm_value": "house",
                "housenumber": "1234",
                "street": "Elm Street",
                "city": "El Cerrito",
                "state": "California",
                "country": "United States",
            },
        });

        let suggestion = photon_suggestion(&house).unwrap();
        check!(suggestion.name == "1234 Elm Street");
        check!(suggestion.kind == "Address");
        check!(suggestion.location_name == "");
        check!(suggestion.address == "1234 Elm Street");
        check!(suggestion.city == "El Cerrito");
        check!(suggestion.context == "El Cerrito, California, United States");

        let nothing = serde_json::json!({
            "geometry": { "coordinates": [-122.31, 37.91] },
            "properties": { "osm_key": "building", "osm_value": "yes" },
        });
        check!(photon_suggestion(&nothing).is_none());
    }

    fn exchange() -> SubmissionExchange {
        SubmissionExchange {
            exchange_id: Ulid::new().to_string(),
            path_id: 42,
            name: "SciStarter Australia".to_string(),
            notice: String::new(),
            restricted_add: false,
        }
    }

    #[test]
    fn the_exchange_notice_names_the_reviewer_and_offers_scistarter_instead() {
        let exchange = exchange();
        let html = ExchangeNotice {
            exchange: Some(&exchange),
            publishes: false,
            noun: "event",
            path: "/add/event",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            "You&rsquo;re adding this event through <strong>SciStarter Australia</strong>, \
             who will be responsible for reviewing it."
        ));
        check!(html.contains(r#"href="/add/event?exchange=" hx-post="/add/exchange/clear""#));
        check!(!html.contains("hx-swap-oob"));
    }

    #[test]
    fn an_exchanges_own_notice_replaces_the_standard_sentence() {
        let exchange = SubmissionExchange {
            notice: "The Australian volunteer will review <your> submission.".to_string(),
            ..exchange()
        };
        let html = ExchangeNotice {
            exchange: Some(&exchange),
            publishes: false,
            noun: "project",
            path: "/add/project",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains("The Australian volunteer will review &lt;your&gt; submission."));
        check!(!html.contains("responsible for reviewing"));
        check!(html.contains(r#"href="/add/project?exchange=" hx-post="/add/exchange/clear""#));
    }

    #[test]
    fn an_exchange_that_publishes_what_its_people_add_says_so() {
        let exchange = SubmissionExchange {
            notice: "The Australian volunteer will review your submission.".to_string(),
            restricted_add: true,
            ..exchange()
        };
        let html = ExchangeNotice {
            exchange: Some(&exchange),
            publishes: true,
            noun: "event",
            path: "/add/event",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            "You&rsquo;re adding this event to <strong>SciStarter Australia</strong>, \
             which will publish it as soon as you submit it."
        ));
        check!(!html.contains("review"));
    }

    #[test]
    fn without_an_exchange_the_notice_is_empty() {
        let html = ExchangeNotice {
            exchange: None,
            publishes: false,
            noun: "project",
            path: "/add/project",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains(r#"<div id="submission-exchange">"#));
        check!(!html.contains("adding this"));
        check!(!html.contains("<input"));
    }

    #[test]
    fn choosing_scistarter_also_empties_the_forms_exchange_field() {
        let html = ExchangeNotice {
            exchange: None,
            publishes: false,
            noun: "",
            path: "",
            oob: true,
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            r#"<input type="hidden" id="submission-exchange-field" name="exchange" value="" hx-swap-oob="true">"#
        ));
        check!(!html.contains("adding this"));
    }

    #[test]
    fn a_remembered_exchange_lapses_once_left_unused() {
        let used: jiff::Timestamp = "2026-11-11T09:00:00Z".parse().unwrap();
        let remembered = RememberedExchange {
            path_id: "42".to_string(),
            used,
        };

        check!(!remembered.lapsed("2026-11-11T13:00:00Z".parse().unwrap()));
        check!(remembered.lapsed("2026-11-11T13:00:01Z".parse().unwrap()));
    }

    #[test]
    fn logging_in_returns_to_the_same_exchange() {
        let query = AddQuery {
            exchange: Some("42".to_string()),
        };

        let response = query.login_redirect("/add/project").into_response();

        check!(
            response
                .headers()
                .get(poem::http::header::LOCATION)
                .unwrap()
                == "/login?next=%2Fadd%2Fproject%3Fexchange%3D42"
        );
    }

    /// The toggle's radio for a mode, as `picker` renders it.
    fn toggle_radio(html: &str, value: &str) -> Option<String> {
        let start = html.find(&format!(
            r#"<input type="radio" name="location_mode" value="{value}""#
        ))?;
        let end = start + html[start..].find('>')?;
        Some(html[start..=end].to_string())
    }

    fn picker(mode: &str) -> LocationPicker {
        LocationPicker::build(mode, "", "", "", "", "", "", "", "", "", "", "")
    }

    #[test]
    fn the_kind_of_venue_is_asked_under_the_location_note() {
        let venues = vec![
            ChoiceValue::sample(ChoiceList::EventVenue, "library", "Library", Some(406)),
            ChoiceValue::sample(
                ChoiceList::EventVenue,
                "museum-event",
                "Museum event",
                Some(190),
            ),
        ];
        let html = picker("in_person")
            .for_events()
            .with_venues(venues.clone(), "library")
            .render_once()
            .unwrap();

        // The kind of venue follows the note, as the event page lists them.
        let at = |text: &str| html.find(text).unwrap();
        let kind = at("<legend>Kind of venue</legend>");
        check!(at("Venue &amp; address details") < at(r#"data-mode="region""#));
        check!(at(r#"data-mode="region""#) < at("Location note"));
        check!(at("Location note") < kind);
        check!(!html.contains("data-mode-link"));
        // One answer, or none of them.
        check!(html.contains(r#"type="radio" name="venue" value="library" checked"#));
        check!(html.contains(r#"type="radio" name="venue" value="museum-event">"#));
        check!(html.contains(r#"type="radio" name="venue" value="">"#));
        check!(kind < at("None of these"));

        // Nothing is picked until one is; "None of these" takes a pick back.
        let html = picker("in_person")
            .for_events()
            .with_venues(venues, "")
            .render_once()
            .unwrap();
        check!(!html.contains(r#"name="venue" value="library" checked"#));
        check!(html.contains(r#"type="radio" name="venue" value="">"#));

        let html = picker("in_person")
            .with_venues(Vec::new(), "")
            .render_once()
            .unwrap();
        check!(!html.contains("Kind of venue"));
    }

    #[test]
    fn an_online_event_is_asked_no_location_note() {
        let note = |html: &str| {
            let at = html
                .find(r#"<details class="quiet-disclosure location-note""#)
                .unwrap();
            html[at..at + html[at..].find('>').unwrap()].to_string()
        };

        let online_event = picker("online").for_events().render_once().unwrap();
        check!(note(&online_event).contains(" data-no-online-note"));
        check!(note(&online_event).ends_with(" hidden"));

        let in_person_event = picker("in_person").for_events().render_once().unwrap();
        check!(note(&in_person_event).contains(" data-no-online-note"));
        check!(!note(&in_person_event).ends_with(" hidden"));

        // A project joined online may still say where.
        let online_project = picker("online").render_once().unwrap();
        check!(!note(&online_project).contains("data-no-online-note"));
        check!(!note(&online_project).ends_with(" hidden"));
    }

    #[test]
    fn an_area_may_be_said_in_a_location_note() {
        let note_open = |html: &str| {
            let at = html
                .find(r#"<details class="quiet-disclosure location-note""#)
                .unwrap();
            html[at..at + html[at..].find('>').unwrap()].contains(" open")
        };
        let html = picker("region").for_events().render_once().unwrap();
        check!(html.contains("Mark the area on the map, describe it in a location note, or both."));
        check!(html.contains("<summary>+ Add a location note</summary>"));
        check!(!note_open(&html));
        check!(html.contains(r#"data-problem-for="regions" aria-describedby="regions-help""#));

        // Refused without either, both are marked, and the note is open.
        let error = FormError::missing("regions", "Mark the area.").also("location_description");
        let html = picker("region")
            .for_events()
            .errors(&error.into())
            .render_once()
            .unwrap();
        check!(note_open(&html));
        check!(html.contains(
            r#"data-problem-for="regions" aria-invalid="true" aria-describedby="regions-problem regions-help""#
        ));
        check!(html.contains(r#"<p id="regions-problem" class="field-problem" data-for="regions location_description">"#));
    }

    #[test]
    fn an_event_is_asked_no_link_with_its_location() {
        let html = picker("online").for_events().render_once().unwrap();
        check!(!html.contains(r#"name="url""#));
        check!(!html.contains("virtual_join"));

        let html = picker("online").render_once().unwrap();
        check!(html.matches(r#"name="url""#).count() == 1);
    }

    #[test]
    fn words_left_in_the_place_search_stay_there() {
        let html = picker("in_person")
            .with_place_query("Shedd \"Aquarium\"")
            .render_once()
            .unwrap();
        check!(html.contains(r#"name="place_query" value="Shedd &quot;Aquarium&quot;""#));
    }

    #[test]
    fn the_toggle_is_in_person_or_virtual() {
        let html = picker("").for_events().render_once().unwrap();
        check!(html.contains("How will people attend?"));
        for (value, label) in [("in_person", "In person"), ("online", "Virtual")] {
            let radio = toggle_radio(&html, value).unwrap();
            check!(radio.contains(" required"));
            check!(!radio.contains(" checked"));
            check!(html.contains(&format!("<span>{label}</span>")));
        }
        check!(html.matches(r#"name="location_mode""#).count() == 2);
        check!(!html.contains("Hybrid"));

        let html = picker("").render_once().unwrap();
        check!(html.matches(r#"name="location_mode""#).count() == 2);
        check!(!html.contains("Anywhere in the world"));
        check!(!html.contains("Where does it take place?"));
    }

    #[test]
    fn an_in_person_event_is_asked_where_it_takes_place() {
        let place = |html: &str, value: &str| {
            let start = html
                .find(&format!(
                    r#"<input type="radio" name="location_place" value="{value}""#
                ))
                .unwrap();
            html[start..start + html[start..].find('>').unwrap()].to_string()
        };

        // Asked once In person is chosen, under how people attend and before
        // the place search, each answer with its note under its words.
        let html = picker("").for_events().render_once().unwrap();
        check!(html.contains(
            r#"<fieldset class="choice-group" data-only-mode="in_person region anywhere" hidden>"#
        ));
        let at = |text: &str| html.find(text).unwrap();
        check!(at("How will people attend?") < at("Where does it take place?"));
        check!(at("Where does it take place?") < at("Add a place or address"));
        check!(html.contains(
            r#"<span>At one place<span class="radio-option-note">A venue, park, or other address people come to</span></span>"#
        ));
        check!(html.contains("Across an area"));
        check!(html.contains("Anywhere in the world"));
        check!(!html.contains("People take part in person wherever they are"));

        // The answer is the mode the In person answer submits.
        for mode in ["in_person", "region", "anywhere"] {
            let html = picker(mode).for_events().render_once().unwrap();
            check!(html.contains(
                r#"<fieldset class="choice-group" data-only-mode="in_person region anywhere" >"#
            ));
            for (value, _, _) in crate::component::location_picker::PLACE_ANSWERS {
                let radio = place(&html, value);
                check!(radio.contains(" data-mode-choice"));
                check!(
                    radio.contains(" checked") == (value == mode),
                    "{mode}: {radio}"
                );
            }
        }
    }

    #[test]
    fn the_toggle_shows_in_person_for_a_region_or_anywhere() {
        for mode in ["region", "anywhere"] {
            let html = picker(mode).for_events().render_once().unwrap();
            let radio = toggle_radio(&html, mode).unwrap();
            check!(radio.contains(" data-in-person"), "{mode}");
            check!(radio.contains(" checked"), "{mode}");
            check!(toggle_radio(&html, "in_person").is_none(), "{mode}");
        }
    }

    #[test]
    fn a_refused_mode_marks_the_toggle() {
        let error = FormError::at("location_mode", "Choose how people will attend.");
        let html = picker("")
            .for_events()
            .errors(&error.into())
            .render_once()
            .unwrap();
        for value in ["in_person", "online"] {
            check!(
                toggle_radio(&html, value)
                    .unwrap()
                    .contains(r#"aria-invalid="true""#)
            );
        }
    }

    #[test]
    fn the_address_disclosure_reads_as_a_link_until_a_place_is_picked() {
        let html = picker("in_person").render_once().unwrap();
        check!(html.contains(r#"<span class="place-summary" data-place-summary hidden></span>"#));
        check!(html.contains(
            r#"<span class="place-summary-action" data-place-summary-action>Venue &amp; address details</span>"#
        ));
    }
}
