//! The region editor's search (`templates/site/region_editor.stpl.html`,
//! `js/region-editor.js`): civil regions found by name, whose outlines a
//! person adds to the area drawn, as orrery's forms find them (Django's
//! `geo_search` there). The site's own regions are looked through first,
//! and only when none is named so does the search go out to OpenStreetMap.

use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Json, Query, RealIp},
};
use sailfish::TemplateOnce;
use serde::Deserialize;

use common::shared::db;

use crate::middleware::{authorization::Authenticated, same_origin::SameOrigin};

/// Where the search is answered.
pub const SEARCH_PATH: &str = "/add/region-search";

/// Where the map that has nothing drawn yet asks where to start.
pub const CENTRE_PATH: &str = "/add/region-centre";

/// The id of the list the regions found are put in.
pub const RESULTS_ID: &str = "region-search-results";

/// The id of the line that tells, out of sight, what the search found.
pub const STATUS_ID: &str = "region-search-status";

/// The id of the note under the search, which says, where it can be seen,
/// when the search found nothing or couldn't look.
pub const NOTE_ID: &str = "region-search-note";

/// What the note says when the search couldn't look, as orrery's does;
/// js/region-editor.js says it too, when no answer comes back.
pub const UNREACHABLE: &str =
    "Region search isn't working right now. Please draw the area on the map instead.";

/// The fewest characters searched for: fewer find nothing, as orrery's.
const SHORTEST_SEARCH: usize = 4;

/// How far, in degrees, the outlines OpenStreetMap gives are simplified,
/// as orrery simplifies them.
const SIMPLIFIED: &str = "0.05";

/// A region found: its name, and its outline as GeoJSON, a Polygon or a
/// MultiPolygon.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionMatch {
    pub name: String,
    pub geometry: String,
}

/// What a search found, as the region editor's options, and how many, said
/// out of sight. A search that found nothing, or couldn't be made, says so
/// in the note under the search as well.
#[derive(TemplateOnce)]
#[template(path = "site/region_search_results.stpl.html")]
pub struct RegionResults {
    /// The name searched for; `None` for one too short to search, which
    /// says nothing.
    pub searched: Option<String>,
    /// The regions found; `None` when the search couldn't be made.
    pub found: Option<Vec<RegionMatch>>,
}

impl RegionResults {
    /// What the note under the search says, if anything.
    fn note(&self) -> Option<String> {
        let stem = self.searched.as_deref()?;
        match &self.found {
            None => Some(UNREACHABLE.to_string()),
            Some(found) if found.is_empty() => Some(format!(
                "No regions match \u{201c}{stem}\u{201d}. Try another name, or draw the area on the map."
            )),
            Some(_) => None,
        }
    }

    /// What's said aloud of what was found: the note, when there is one.
    fn said(&self) -> String {
        if let Some(note) = self.note() {
            return note;
        }
        match self.options().len() {
            _ if self.searched.is_none() => String::new(),
            1 => "1 region found".to_string(),
            n => format!("{n} regions found"),
        }
    }

    fn options(&self) -> &[RegionMatch] {
        self.found.as_deref().unwrap_or_default()
    }
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
}

/// GET `/add/region-search?q=`: the civil regions named `q`, as options for
/// the region editor's search. A name under four characters finds nothing.
#[handler]
#[tracing::instrument]
pub async fn search(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    Query(query): Query<SearchQuery>,
) -> Result<Response, poem::Error> {
    if user_info.is_none() {
        return Ok(StatusCode::UNAUTHORIZED.into_response());
    }

    let stem = query.q.trim();
    let searched = (stem.chars().count() >= SHORTEST_SEARCH).then(|| stem.to_string());
    let found = if searched.is_some() {
        match find(stem).await {
            Ok(found) => Some(found),
            Err(err) => {
                tracing::warn!("Region search for {stem:?} failed: {err:#}");
                None
            }
        }
    } else {
        Some(Vec::new())
    };

    let html = RegionResults { searched, found }
        .render_once()
        .map_err(poem::error::InternalServerError)?;
    Ok(poem::web::Html(html).into_response())
}

/// The regions named `stem`: the site's own whose names have it in them,
/// or, when there are none, those OpenStreetMap finds.
async fn find(stem: &str) -> Result<Vec<RegionMatch>, anyhow::Error> {
    let local = local(stem).await?;
    if !local.is_empty() {
        return Ok(local);
    }
    nominatim(stem).await
}

/// The site's regions whose names have `stem` in them, in any case.
async fn local(stem: &str) -> Result<Vec<RegionMatch>, anyhow::Error> {
    let pattern = format!("%{}%", escape_like(stem));
    Ok(sqlx::query!(
        r#"select "name", AsGeoJSON("value") as "geometry: String"
           from regions
           where "name" like ? escape '\'
           order by "name""#,
        pattern
    )
    .fetch_all(db())
    .await?
    .into_iter()
    .filter_map(|row| {
        Some(RegionMatch {
            name: row.name,
            geometry: row.geometry?,
        })
    })
    .collect())
}

/// `text` with what `like` reads as a wildcard, and the escape itself,
/// escaped, so that it matches only itself.
fn escape_like(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// A place OpenStreetMap finds, by the fields read of it.
#[derive(Debug, Deserialize)]
struct NominatimPlace {
    display_name: String,
    geojson: Option<serde_json::Value>,
}

/// The places OpenStreetMap's Nominatim finds named `stem` that are areas,
/// their outlines simplified.
async fn nominatim(stem: &str) -> Result<Vec<RegionMatch>, anyhow::Error> {
    let places: Vec<NominatimPlace> = reqwest::Client::new()
        .get("https://nominatim.openstreetmap.org/search")
        .query(&[
            ("q", stem),
            ("format", "jsonv2"),
            ("dedupe", "1"),
            ("polygon_geojson", "1"),
            ("polygon_threshold", SIMPLIFIED),
        ])
        .header("User-Agent", "SciStarter/1.0 (+https://scistarter.org)")
        .header("Accept-Language", "en")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(areas(places))
}

/// Those of `places` whose outline is an area, as matches.
fn areas(places: Vec<NominatimPlace>) -> Vec<RegionMatch> {
    places
        .into_iter()
        .filter_map(|place| {
            let geometry = place.geojson?;
            let kind = geometry.get("type")?.as_str()?;
            matches!(kind, "Polygon" | "MultiPolygon").then(|| RegionMatch {
                name: place.display_name,
                geometry: geometry.to_string(),
            })
        })
        .collect()
}

/// GET `/add/region-centre`: where the visitor is, by their network address,
/// as `[longitude, latitude]`, for a map with nothing drawn yet to start
/// from, as orrery's does; `null` where that isn't known.
#[handler]
#[tracing::instrument]
pub async fn centre(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    RealIp(client_ip): RealIp,
) -> Response {
    if user_info.is_none() {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let point = crate::search::location::visitor(client_ip)
        .await
        .point
        .map(|point| [point.longitude, point.latitude]);
    Json(point).into_response()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn region(name: &str) -> RegionMatch {
        RegionMatch {
            name: name.to_string(),
            geometry: r#"{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]}"#.to_string(),
        }
    }

    fn render(found: Option<Vec<RegionMatch>>, searched: bool) -> String {
        RegionResults {
            searched: searched.then(|| "Ohio".to_string()),
            found,
        }
        .render_once()
        .unwrap()
    }

    #[test]
    fn each_region_found_is_an_option_carrying_its_outline() {
        let html = render(Some(vec![region("Ohio"), region("Cook <County>")]), true);

        check!(html.contains(r#"<li id="region-search-results-0" role="option" aria-selected="false" data-geometry="{&quot;type&quot;:&quot;Polygon&quot;"#));
        check!(html.contains(r#"<span class="place-name">Cook &lt;County&gt;</span>"#));
        check!(html.contains(
            r#"<span id="region-search-status" hx-swap-oob="innerHTML">2 regions found</span>"#
        ));
    }

    #[test]
    fn how_many_were_found_is_said() {
        check!(render(Some(vec![region("Ohio")]), true).contains(">1 region found</span>"));
        check!(
            render(Some(vec![region("Ohio"), region("Ohio City")]), true)
                .contains(">2 regions found</span>")
        );
        check!(render(Some(vec![]), false).contains(r#"hx-swap-oob="innerHTML"></span>"#));
    }

    /// A search that found nothing, or couldn't look, says so in the note
    /// under the search, as orrery's does, and aloud; one that found
    /// regions, or wasn't made, leaves the note empty and hidden.
    #[test]
    fn nothing_found_and_no_search_are_noted_where_they_can_be_seen() {
        let unreachable =
            "Region search isn&#039;t working right now. Please draw the area on the map instead.";
        let none =
            "No regions match \u{201c}Ohio\u{201d}. Try another name, or draw the area on the map.";
        let html = render(Some(vec![]), true);
        check!(html.contains(&format!(
            r#"<p id="region-search-note" class="field-help region-search-note" data-region-note data-unreachable="{unreachable}" hx-swap-oob="true">{none}</p>"#
        )));
        check!(html.contains(&format!(r#"hx-swap-oob="innerHTML">{none}</span>"#)));

        let html = render(None, true);
        check!(html.contains(&format!(r#"hx-swap-oob="true">{unreachable}</p>"#)));
        check!(html.contains(&format!(r#"hx-swap-oob="innerHTML">{unreachable}</span>"#)));

        for html in [
            render(Some(vec![region("Ohio")]), true),
            render(Some(vec![]), false),
        ] {
            check!(html.contains(&format!(
                r#"<p id="region-search-note" class="field-help region-search-note" data-region-note data-unreachable="{unreachable}" hx-swap-oob="true" hidden></p>"#
            )));
        }
    }

    #[test]
    fn a_name_searched_for_matches_only_itself() {
        check!(escape_like("50%_off\\") == "50\\%\\_off\\\\");
        check!(escape_like("Ohio") == "Ohio");
    }

    #[test]
    fn only_areas_are_offered() {
        let places = serde_json::from_str::<Vec<NominatimPlace>>(
            r#"[
                {"display_name": "Ohio, United States", "geojson": {"type": "Polygon", "coordinates": []}},
                {"display_name": "Ohio Street", "geojson": {"type": "LineString", "coordinates": []}},
                {"display_name": "Ohio City", "geojson": {"type": "Point", "coordinates": [0, 0]}},
                {"display_name": "Ohio River Islands", "geojson": {"type": "MultiPolygon", "coordinates": []}},
                {"display_name": "No outline"}
            ]"#,
        )
        .unwrap();

        let names: Vec<_> = areas(places).into_iter().map(|found| found.name).collect();
        check!(names == ["Ohio, United States", "Ohio River Islands"]);
    }
}
