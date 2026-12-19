//! Featured results: pages staff pick for the words people type that the
//! pages' names don't use ("csm" for Citizen Science Month), which the
//! header's search lists first, marked Featured, as orrery's
//! `src/finder/featured.rs` does.
//!
//! The list is one value, [`FeaturedResults`], kept the same on every
//! instance. Until the cutover, orrery's Django admin is where staff keep
//! it, and each pass of the sync replaces hydra's copy with orrery's whole
//! list (`/staff/sync/featured_results`), so a page staff take off it there
//! goes here too. Staff can edit the copy at `/-admin/featured-results`
//! (`crate::admin::featured_results`), which is where it's kept once orrery
//! is gone.

use anyhow::Error;
use common::{shared::db, transaction::Immediate};
use serde::{Deserialize, Serialize};

use super::words::{comparable, spaced};
use crate::peering::LoadStorePeered;

/// How many featured pages the header lists at most.
const SHOWN: usize = 3;

/// Fewer letters than this, typed, start too many words to suggest a page
/// by: "pro" is mostly people typing "project", not "programming ideas".
const LEAST_START: usize = 4;

/// The label the header gives a featured page.
pub const KIND: &str = "Featured";

/// One featured page: what it's called, where it is, the words that find
/// it, and where it comes among them. It's also what orrery's feed sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeaturedResult {
    pub label: String,
    pub link: String,
    pub terms: Vec<String>,
    pub position: i64,
}

/// How a page fits what was typed: as one of its terms, or as the start of
/// one. A term comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    Term,
    Start,
}

impl FeaturedResult {
    /// How the page fits `typed`, if it does.
    fn fit(&self, typed: &str) -> Option<Fit> {
        let key = comparable(typed);
        if self.terms.iter().any(|term| comparable(term) == key) {
            return Some(Fit::Term);
        }
        let typed = spaced(typed);
        if typed.chars().count() >= LEAST_START
            && self
                .terms
                .iter()
                .any(|term| spaced(term).starts_with(&typed))
        {
            return Some(Fit::Start);
        }
        None
    }

    /// The page as staff gave it, trimmed, without empty terms; `None` for
    /// one without a label or a link.
    fn tidied(self) -> Option<FeaturedResult> {
        let label = self.label.trim().to_owned();
        let link = self.link.trim().to_owned();
        if label.is_empty() || link.is_empty() {
            return None;
        }
        let terms = self
            .terms
            .iter()
            .map(|term| term.trim())
            .filter(|term| !term.is_empty())
            .map(str::to_owned)
            .collect();
        Some(FeaturedResult {
            label,
            link,
            terms,
            position: self.position,
        })
    }
}

/// Every featured page, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeaturedResults {
    results: Vec<FeaturedResult>,
}

impl FeaturedResults {
    /// The list of `results`, in order of position and label. A page is
    /// listed once, however its address is capitalized: the first, in that
    /// order, of those at one address is kept.
    pub fn new(results: Vec<FeaturedResult>) -> Self {
        let mut results: Vec<FeaturedResult> = results
            .into_iter()
            .filter_map(FeaturedResult::tidied)
            .collect();
        results.sort_by(|a, b| (a.position, &a.label).cmp(&(b.position, &b.label)));
        let mut seen = std::collections::HashSet::new();
        results.retain(|result| seen.insert(result.link.to_ascii_lowercase()));
        FeaturedResults { results }
    }

    /// The list as it's kept, or an empty one when it can't be read: the
    /// header's search goes on without featured pages rather than failing.
    pub async fn current() -> FeaturedResults {
        match FeaturedResults::load(()).await {
            Ok(results) => results,
            Err(e) => {
                tracing::warn!("featured results not read: {e:#}");
                FeaturedResults::default()
            }
        }
    }

    pub fn all(&self) -> &[FeaturedResult] {
        &self.results
    }

    pub fn into_all(self) -> Vec<FeaturedResult> {
        self.results
    }

    /// The pages that fit `typed`, best first: those it's a term of before
    /// those it starts a term of, then by position and label. At most
    /// [`SHOWN`].
    pub fn fitting(&self, typed: &str) -> Vec<&FeaturedResult> {
        let mut fitting: Vec<(Fit, &FeaturedResult)> = self
            .results
            .iter()
            .filter_map(|result| result.fit(typed).map(|fit| (fit, result)))
            .collect();
        fitting.sort_by(|(a_fit, a), (b_fit, b)| {
            (a_fit, a.position, &a.label).cmp(&(b_fit, b.position, &b.label))
        });
        fitting
            .into_iter()
            .map(|(_, result)| result)
            .take(SHOWN)
            .collect()
    }
}

/// Why a change to the list was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The page has no label or no address.
    Incomplete,
    /// Another page on the list has the address.
    Listed,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Refusal::Incomplete => "A featured page needs a label and an address.",
            Refusal::Listed => "Another featured page has that address.",
        }
    }
}

impl FeaturedResults {
    /// The list with `result` in it, in place of the page that was at
    /// `was`, if one was.
    pub fn with(&self, was: Option<&str>, result: FeaturedResult) -> Result<Self, Refusal> {
        let result = result.tidied().ok_or(Refusal::Incomplete)?;
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        let mut results: Vec<FeaturedResult> = self
            .results
            .iter()
            .filter(|listed| !was.is_some_and(|was| same(&listed.link, was.trim())))
            .cloned()
            .collect();
        if results
            .iter()
            .any(|listed| same(&listed.link, &result.link))
        {
            return Err(Refusal::Listed);
        }
        results.push(result);
        Ok(FeaturedResults::new(results))
    }

    /// The list without the page at `link`.
    pub fn without(&self, link: &str) -> Self {
        FeaturedResults {
            results: self
                .results
                .iter()
                .filter(|listed| !listed.link.eq_ignore_ascii_case(link.trim()))
                .cloned()
                .collect(),
        }
    }
}

impl LoadStorePeered for FeaturedResults {
    type DatabaseKey = ();

    const GROUP: &str = "featured_results";

    #[tracing::instrument]
    async fn save_to_database(&self) -> Result<(), Error> {
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        sqlx::query!(r#"DELETE FROM "featured_results""#)
            .execute(&mut tx)
            .await?;
        for result in &self.results {
            let terms = serde_json::to_string(&result.terms)?;
            sqlx::query!(
                r#"INSERT INTO "featured_results" ("link", "label", "terms", "position")
                   VALUES (?, ?, ?, ?)"#,
                result.link,
                result.label,
                terms,
                result.position,
            )
            .execute(&mut tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    #[tracing::instrument]
    async fn read_from_database(_key: ()) -> Result<Self, Error> {
        let rows =
            sqlx::query!(r#"SELECT "link", "label", "terms", "position" FROM "featured_results""#)
                .fetch_all(db())
                .await?;
        let results = rows
            .into_iter()
            .map(|row| {
                Ok(FeaturedResult {
                    label: row.label,
                    link: row.link,
                    terms: serde_json::from_str(&row.terms)?,
                    position: row.position,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(FeaturedResults::new(results))
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn page(label: &str, link: &str, terms: &[&str], position: i64) -> FeaturedResult {
        FeaturedResult {
            label: label.into(),
            link: link.into(),
            terms: terms.iter().map(|term| (*term).into()).collect(),
            position,
        }
    }

    fn list() -> FeaturedResults {
        FeaturedResults::new(vec![
            page(
                "Citizen Science Month",
                "/citizensciencemonth",
                &["csm", "citizen science month"],
                1,
            ),
            page(
                "CSM Resources",
                "/csm-resources",
                &["csm", "csm resources"],
                2,
            ),
            page(
                "Library Network",
                "/library",
                &["library", "librarians", "libraries"],
                3,
            ),
            page(
                "Find a Library",
                "/find-a-library",
                &["library", "find a library"],
                4,
            ),
            page("Citizen Science Kits", "/kits", &["kit", "library"], 5),
            page("Library Training", "/library-training", &["librarian"], 6),
            page(
                "Programming Ideas",
                "/programming",
                &["programming ideas"],
                7,
            ),
            page("Extra", "/extra", &["library"], 8),
        ])
    }

    fn labels(list: &FeaturedResults, typed: &str) -> Vec<String> {
        list.fitting(typed)
            .into_iter()
            .map(|result| result.label.clone())
            .collect()
    }

    #[test]
    fn a_term_fits_whatever_its_case_spacing_or_plural() {
        check!(labels(&list(), "CSM") == ["Citizen Science Month", "CSM Resources"]);
        check!(labels(&list(), "  citizen   Science month ") == ["Citizen Science Month"]);
        check!(labels(&list(), "kits") == ["Citizen Science Kits"]);
        check!(labels(&list(), "kit") == ["Citizen Science Kits"]);
        check!(labels(&list(), "librarian") == ["Library Network", "Library Training"]);
    }

    #[test]
    fn the_start_of_a_term_fits_from_four_letters() {
        check!(labels(&list(), "pro").is_empty());
        check!(labels(&list(), "lib").is_empty());
        check!(labels(&list(), "prog") == ["Programming Ideas"]);
        check!(labels(&list(), "find a") == ["Find a Library"]);
    }

    #[test]
    fn terms_come_before_starts_then_position_and_three_at_most() {
        check!(
            labels(&list(), "library")
                == ["Library Network", "Find a Library", "Citizen Science Kits"]
        );
        // "libr" is no page's term, so every page it starts a term of fits
        // alike, in order of position.
        check!(
            labels(&list(), "libr")
                == ["Library Network", "Find a Library", "Citizen Science Kits"]
        );
        let few = FeaturedResults::new(vec![
            page("Starts", "/starts", &["librarians"], 1),
            page("Term", "/term", &["libra"], 2),
        ]);
        check!(labels(&few, "libra") == ["Term", "Starts"]);
    }

    #[test]
    fn staff_change_a_page_add_one_or_take_one_off() {
        let list = FeaturedResults::new(vec![
            page("Kits", "/kits", &["kit"], 2),
            page("Library", "/library", &["library"], 1),
        ]);

        let moved = list
            .with(
                Some("/KITS"),
                page("Kits", "/citizen-science-kits", &["kit", "kits "], 0),
            )
            .unwrap();
        check!(
            moved.all()
                == [
                    page("Kits", "/citizen-science-kits", &["kit", "kits"], 0),
                    page("Library", "/library", &["library"], 1),
                ]
        );

        check!(list.with(None, page("Again", "/Library", &[], 3)) == Err(Refusal::Listed));
        check!(list.with(Some("/kits"), page("Kits", "/library", &[], 3)) == Err(Refusal::Listed));
        check!(list.with(None, page(" ", "/x", &[], 3)) == Err(Refusal::Incomplete));
        check!(
            list.with(None, page("New", "/new", &["new"], 9))
                .unwrap()
                .all()
                .len()
                == 3
        );

        check!(list.without("/Kits").all() == [page("Library", "/library", &["library"], 1)]);
    }

    #[test]
    fn a_page_is_listed_once_and_one_without_a_label_or_link_not_at_all() {
        let list = FeaturedResults::new(vec![
            page("Second", "/Library", &["library"], 2),
            page("First", "/library", &["library", " ", ""], 1),
            page("", "/nameless", &["library"], 0),
            page("Nowhere", "  ", &["library"], 0),
        ]);
        check!(list.all() == [page("First", "/library", &["library"], 1)]);
    }
}
