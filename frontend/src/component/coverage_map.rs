//! A page's map dialog, for a page that lists several areas, on cards say:
//! each area's [`CoverageMapOpener`] opens the page's one
//! [`CoverageMapDialog`] on that area, as orrery's
//! `src/components/coverage_map.rs` does. The dialog's behaviour is
//! `static/js/detail-dialogs.js`.

use sailfish::TemplateOnce;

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
