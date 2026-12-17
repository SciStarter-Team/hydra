//! `/-admin/featured-results`: the pages the header's search lists first,
//! marked Featured, for the words staff give them ([`crate::search::featured`]).
//!
//! Until the cutover the list is orrery's, copied here each hour, which
//! replaces any change made here; the page says so.

use poem::{
    Endpoint, Route, get, handler,
    web::{Form, Html, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;

use crate::{
    component::{AdminLayout, Component},
    middleware::authorization::Authenticated,
    peering::LoadStorePeered,
    search::featured::{FeaturedResult, FeaturedResults},
};

pub fn routes() -> impl Endpoint {
    Route::new().at("/", get(page).post(keep).delete(remove))
}

#[derive(TemplateOnce)]
#[template(path = "admin/featured_results.stpl.html")]
struct Page {
    list: FeaturedList,
}

/// The part of the page a change replaces: every page on the list, each
/// in a form of its own, and one to add a page.
#[derive(TemplateOnce)]
#[template(path = "admin/featured_results_list.stpl.html")]
pub struct FeaturedList {
    pub results: Vec<FeaturedResult>,
    pub problem: Option<&'static str>,
}

impl FeaturedList {
    fn of(results: FeaturedResults, problem: Option<&'static str>) -> Self {
        FeaturedList {
            results: results.into_all(),
            problem,
        }
    }

    /// Where the page at `link` is taken off the list.
    pub fn removal(link: &str) -> String {
        format!(
            "/-admin/featured-results?link={}",
            urlencoding::encode(link)
        )
    }
}

#[handler]
async fn page(Authenticated(user): Authenticated) -> Result<poem::Response, anyhow::Error> {
    let content = Page {
        list: FeaturedList::of(FeaturedResults::load(()).await?, None),
    };
    let prepared = AdminLayout::new("Featured Results", content)
        .with_sidebar_active("featured-results")
        .prepare(user)
        .await?;

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(prepared.render_once()?))
}

/// A page, as one of the list's forms gives it.
#[derive(Deserialize)]
struct Given {
    /// The address of the page this was, for one on the list already.
    #[serde(default)]
    was: String,
    label: String,
    link: String,
    /// The words that find it, separated by commas.
    terms: String,
    position: i64,
}

/// Put a page on the list, or change one on it; the list, as it now
/// stands.
#[handler]
async fn keep(Form(given): Form<Given>) -> Result<Html<String>, anyhow::Error> {
    let current = FeaturedResults::load(()).await?;
    let was = Some(given.was.as_str()).filter(|was| !was.trim().is_empty());
    let result = FeaturedResult {
        label: given.label,
        link: given.link,
        terms: given.terms.split(',').map(str::to_owned).collect(),
        position: given.position,
    };
    let list = match current.with(was, result) {
        Ok(changed) => {
            changed.store().await?;
            FeaturedList::of(changed, None)
        }
        Err(refusal) => FeaturedList::of(current, Some(refusal.message())),
    };
    Ok(Html(list.render_once()?))
}

#[derive(Deserialize)]
struct Removal {
    link: String,
}

/// Take the page at a link off the list; the list, as it now stands.
#[handler]
async fn remove(Query(removal): Query<Removal>) -> Result<Html<String>, anyhow::Error> {
    let changed = FeaturedResults::load(()).await?.without(&removal.link);
    changed.store().await?;
    Ok(Html(FeaturedList::of(changed, None).render_once()?))
}
