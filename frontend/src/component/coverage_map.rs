//! A project's or an event's area on a map, as orrery's
//! `src/components/coverage_map.rs` shows one: on a page that shows one
//! area, its [`CoverageMap`], a "View map…" toggle that shows the map in its
//! place; on a page that lists several areas, on cards say, each area's
//! [`CoverageMapOpener`], which opens the page's one [`CoverageMapDialog`] on
//! that area. Neither fetches MapLibre until a reader asks for a map
//! (`scistarter_maps.load()`, static/js/area-map.js). The toggle's behaviour
//! is `static/js/coverage-map.js`, the dialog's `static/js/detail-dialogs.js`.

use sailfish::TemplateOnce;

/// One area's "View map…" toggle, which shows its map in its place and
/// hides it again, with the scripts that do so: `geojson` is the area, as
/// the `coverage_display` view writes it for a map. Each on a page has its
/// own `key` (empty for a page's only one).
#[derive(TemplateOnce)]
#[template(path = "site/coverage_map_toggle.stpl.html")]
pub struct CoverageMap<'a> {
    pub geojson: &'a str,
    pub key: &'a str,
}

/// The id of the page's [`CoverageMapDialog`], which every
/// [`CoverageMapOpener`] opens.
pub const DIALOG_ID: &str = "coverage-dialog";

/// The page's map dialog, titled and drawn by the opener that opens it.
/// Once to a page.
#[derive(TemplateOnce)]
#[template(path = "site/coverage_map_dialog.stpl.html")]
pub struct CoverageMapDialog;

/// One area's "View map" link, which opens the page's
/// [`CoverageMapDialog`] on it: `name` is what the dialog calls it, and
/// `fallback` where the link goes without scripts, a page that shows the
/// map itself. Each on a page has its own `key`.
#[derive(TemplateOnce)]
#[template(path = "site/coverage_map_opener.stpl.html")]
pub struct CoverageMapOpener<'a> {
    pub geojson: &'a str,
    pub key: &'a str,
    pub name: &'a str,
    pub fallback: &'a str,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// The map waits behind its toggle, hidden, with the area beside it in a
    /// form no `</script>` in it can end early.
    #[test]
    fn the_map_waits_behind_its_toggle() {
        let html = CoverageMap {
            geojson: r#"{"type":"Polygon","name":"</script>"}"#,
            key: "",
        }
        .render_once()
        .unwrap();

        check!(html.contains(r##"<a href="#coverage-map" id="coverage-map-toggle" role="button" aria-expanded="false" aria-controls="coverage-map" data-coverage-map="coverage-geojson">View map&hellip;</a>"##));
        check!(html.contains(r#"<div class="ss-map reset-exempt" id="coverage-map" hidden>"#));
        check!(html.contains(r#"<script id="coverage-geojson" type="application/json">{"type":"Polygon","name":"<\/script>"}</script>"#));
        check!(html.contains(r#"<script src="/-static/js/coverage-map.js" defer></script>"#));
    }

    /// A map's area is read from the `coverage_display` view, which writes a
    /// project's or an event's to six places, without the vertices too small
    /// to see at the area's own scale, as orrery's `coverage_display_geojson`
    /// does.
    #[tokio::test]
    async fn an_area_is_simplified_for_its_map() {
        use crate::search::fixtures::{add_event, add_project};

        let pool = crate::test_db::database(None).await;
        // A notch a ten-thousandth deep in an area about one across, less
        // than its five-hundredth.
        let notched = "regions = MultiPolygonFromText(\
            'MULTIPOLYGON(((0 0, 0.5 0.0001, 1.123456789 0, 1 1, 0 1, 0 0)))', 4326)";
        add_project(&pool, "notched", "Notched", notched).await;
        add_event(&pool, "notched-event", "Notched", 1, notched).await;
        add_project(&pool, "nowhere", "Nowhere", "").await;

        let shown = |target: &'static str| {
            sqlx::query_scalar::<_, Option<String>>(
                "SELECT geojson FROM coverage_display WHERE target = ?",
            )
            .bind(target)
            .fetch_optional(&pool)
        };
        let simplified =
            r#"{"type":"Polygon","coordinates":[[[0,0],[1.123457,0],[1,1],[0,1],[0,0]]]}"#;
        check!(shown("notched").await.unwrap() == Some(Some(simplified.to_string())));
        check!(shown("notched-event").await.unwrap() == Some(Some(simplified.to_string())));
        check!(shown("nowhere").await.unwrap() == None);
    }
}
