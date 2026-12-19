//! What the two finder pages share, as orrery's `src/finder/view.rs`: the
//! addresses of their searches, how they count what they found, the chips
//! of what narrows a search, the checkboxes of a list to narrow by, each
//! card's map opener, and the record of a search kept for analytics.

use std::collections::HashMap;

use common::{message::log::SearchEvent, timestring::TimeString};
use sailfish::TemplateOnce;
use ulid::Ulid;
use urlencoding::encode;

use super::{
    card::{Card, FinderCard},
    link::choice_param,
    query::{Filter, FinderQuery, Tier},
};
use crate::{
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    component::coverage_map::CoverageMapOpener,
    middleware::analytics::{Device, Interaction},
    number::thousands,
};

/// `path` with `params` as its query string.
pub fn address(path: &str, params: &[(&str, String)]) -> String {
    if params.is_empty() {
        return path.to_owned();
    }
    let query = params
        .iter()
        .map(|(name, value)| format!("{name}={}", encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{path}?{query}")
}

/// Which of the results page `page` shows, `size` to a page: "1–10 of
/// 1,711".
pub fn showing(page: u32, size: u32, total: u32) -> String {
    let first = i64::from(page.max(1) - 1) * i64::from(size) + 1;
    let last = (i64::from(page.max(1)) * i64::from(size)).min(i64::from(total));
    format!(
        "{}–{} of {}",
        thousands(first),
        thousands(last),
        thousands(i64::from(total))
    )
}

/// A filter the results were found with, and the search without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub label: String,
    pub address: String,
}

/// A list a finder's form offers to narrow by, as a checkbox for each
/// value: every value not retired, and any retired one the search asked
/// for. A list longer than eight scrolls in its box.
#[derive(TemplateOnce)]
#[template(path = "finder/choice_checks.stpl.html")]
pub struct ChoiceChecks<'a> {
    pub legend: &'static str,

    /// Whether the legend is only for screen readers, under a heading that
    /// already says it.
    pub legend_hidden: bool,

    /// The parameter the form gives the values as.
    pub name: &'static str,
    pub offered: Vec<&'a ChoiceValue>,
    pub chosen: &'a [String],

    /// How many results choosing each value would add, by slug, when the
    /// list is counted ([`ChoiceChecks::counted`]).
    pub counts: Option<&'a HashMap<String, u32>>,
}

impl<'a> ChoiceChecks<'a> {
    /// The checkboxes of `list`, the slugs in `chosen` checked.
    pub fn of(
        list: ChoiceList,
        legend: &'static str,
        lists: &'a ChoiceLists,
        chosen: &'a [String],
    ) -> ChoiceChecks<'a> {
        ChoiceChecks {
            legend,
            legend_hidden: false,
            name: choice_param(list),
            offered: lists
                .get(list)
                .iter()
                .filter(|value| value.deprecated.is_none() || chosen.contains(&value.slug))
                .collect(),
            chosen,
            counts: None,
        }
    }

    /// The same, each value with how many results choosing it would add,
    /// by `counts`; a value that would add none isn't offered, unless it's
    /// chosen.
    pub fn counted(self, counts: &'a HashMap<String, u32>) -> ChoiceChecks<'a> {
        let chosen = self.chosen;
        ChoiceChecks {
            offered: self
                .offered
                .into_iter()
                .filter(|value| counts.contains_key(&value.slug) || chosen.contains(&value.slug))
                .collect(),
            counts: Some(counts),
            ..self
        }
    }

    /// How many results choosing `value` would add, when the list is
    /// counted.
    fn count(&self, value: &ChoiceValue) -> Option<u32> {
        self.counts
            .map(|counts| counts.get(&value.slug).copied().unwrap_or(0))
    }

    /// The same, its legend only for screen readers.
    pub fn legend_hidden(self) -> ChoiceChecks<'a> {
        ChoiceChecks {
            legend_hidden: true,
            ..self
        }
    }

    /// The slugs chosen that aren't offered, for being in no list, each
    /// with the parameter it's given as.
    pub fn unoffered(self) -> impl Iterator<Item = (&'static str, &'a String)> {
        let ChoiceChecks {
            name,
            offered,
            chosen,
            ..
        } = self;
        chosen
            .iter()
            .filter(move |slug| !offered.iter().any(|value| value.slug == **slug))
            .map(move |slug| (name, slug))
    }

    /// Whether the list scrolls in its box.
    fn is_long(&self) -> bool {
        self.offered.len() > 8
    }
}

/// The "View map" link for a card's area, when it has one to draw, which
/// opens the page's map dialog on it; `index` tells the cards on a page
/// apart.
pub fn coverage_opener(card: &Card, index: usize) -> String {
    let Some(geojson) = card.coverage() else {
        return String::new();
    };
    let key = format!("-{index}");
    CoverageMapOpener {
        geojson,
        key: &key,
        name: &card.name,
        fallback: &card.link(),
    }
    .render_once()
    .unwrap_or_default()
}

/// The finders' location box: a place's name, typed or picked from the
/// autocomplete that `js/finder.js` puts over it (OpenCage's, and postal
/// codes from `/-zipcode`), with the coordinates of a place picked. Without
/// scripts, the name alone, which the server looks up
/// ([`super::location::resolve`]).
#[derive(TemplateOnce)]
#[template(path = "finder/location.stpl.html")]
pub struct LocationBox<'a> {
    pub name: &'a str,
    pub longitude: Option<f64>,
    pub latitude: Option<f64>,
    pub geosearch_key: &'a str,
}

/// What a finder heads the results that have only some of the search's
/// words with, in orrery's words.
pub const SOME_OF_YOUR_WORDS: &str = "Results with some of your words";

/// A finder's list of cards, in the order found: those with every word of
/// the search, then, under [`SOME_OF_YOUR_WORDS`], those with only some, as
/// orrery's finder lists them. Without a phrase, every card is the first
/// kind.
#[derive(TemplateOnce)]
#[template(path = "finder/matched_cards.stpl.html")]
pub struct MatchedCards<'a> {
    every_word: Vec<FinderCard<'a>>,
    some_words: Vec<FinderCard<'a>>,

    /// The id of the heading over those with only some.
    heading_id: String,
}

impl<'a> MatchedCards<'a> {
    /// `cards`, which a search lists best tier first, the heading over
    /// those with only some of its words given the id `heading_id`.
    pub fn of(cards: impl IntoIterator<Item = FinderCard<'a>>, heading_id: String) -> Self {
        let (every_word, some_words) = cards
            .into_iter()
            .partition(|card| card.card.tier.is_none_or(|tier| tier.has_every_term()));
        MatchedCards {
            every_word,
            some_words,
            heading_id,
        }
    }
}

/// Whether `req` is a search to log: somebody's own, a click by the shared
/// request rules (`common::request_kind`), as orrery logs its finders'
/// searches. A search made with htmx is as much somebody's as a page load;
/// a prefetch, a probe or an automated request isn't, and nor is a page
/// brought back from history, which is no new search.
pub fn is_logged_search(req: &poem::Request) -> bool {
    crate::request_kind::evidence(req).kind() == common::request_kind::RequestKind::Click
        && !req.headers().contains_key("HX-History-Restore-Request")
}

/// A finder search, as the log keeps it (`log.search_event`).
pub struct SearchLog<'a> {
    pub query: &'a FinderQuery,

    /// The lists the query's choices are of, which the log names them by.
    pub lists: &'a ChoiceLists,

    pub user_id: Option<Ulid>,
    pub device: &'a Device,
    pub interaction: &'a Interaction,
    pub page: u32,
    pub total: u32,

    /// The best tier the search found anything by, when it found something
    /// by a phrase ([`FinderPage::tier`](super::query::FinderPage::tier)).
    pub tier: Option<Tier>,

    /// The words as typed, when filters were read from them
    /// ([`crate::search::inferred`]), and whether what was read found
    /// nothing, so that the words as typed were searched instead.
    pub typed: Option<&'a str>,
    pub fell_back: bool,

    /// Where the Event Finder looked (its `where`); the Project Finder's
    /// is "online" when it asked for what can be done online.
    pub location_type: Option<String>,

    /// The Event Finder's days, as `YYYY-MM-DD`, and whether it looked at
    /// events that are over.
    pub event_start: Option<String>,
    pub event_end: Option<String>,
    pub show_past: bool,
}

impl SearchLog<'_> {
    /// Sends the record on, without waiting: a failure is only logged. An
    /// agent's search (crate::agent) is not recorded.
    pub fn send(self) {
        if common::agent::is_serving() {
            return;
        }

        let query = self.query;
        let has_phrase = !query.phrase.trim().is_empty();
        let has_place = query.longitude.is_some() && query.latitude.is_some();
        let search_type = match (has_phrase, has_place) {
            (true, true) => "text_location",
            (false, true) => "location_only",
            (true, false) => "text_only",
            (false, false) => "browse_all",
        };

        let names = |list: ChoiceList, slugs: &[String]| -> Option<String> {
            if slugs.is_empty() {
                return None;
            }
            let values = self.lists.get(list);
            let named: Vec<&str> = slugs
                .iter()
                .map(|slug| {
                    values
                        .iter()
                        .find(|value| value.slug == *slug)
                        .map_or(slug.as_str(), |value| value.name.as_str())
                })
                .collect();
            serde_json::to_string(&named).ok()
        };
        let filters = (!query.filters.is_empty())
            .then(|| {
                serde_json::to_string(
                    &query
                        .filters
                        .iter()
                        .map(|filter| logged_filter(*filter))
                        .collect::<Vec<_>>(),
                )
                .ok()
            })
            .flatten();
        let kinds = match (query.projects, query.events) {
            (true, true) => "project,event",
            (true, false) => "project",
            (false, true) => "event",
            (false, false) => "none",
        };
        let location_type = self
            .location_type
            .or_else(|| query.has(Filter::Online).then(|| "online".to_owned()));

        let event = SearchEvent {
            when: TimeString::now().to_string(),
            device_id: self.device.as_ref().to_owned(),
            interaction_id: self.interaction.as_ref().to_owned(),
            user_id: self.user_id.map(|user_id| user_id.to_string()),
            query_text: has_phrase.then(|| query.phrase.trim().to_owned()),
            lat: query.latitude,
            lng: query.longitude,
            location_name: (!query.location.is_empty()).then(|| query.location.clone()),
            location_type,
            topics: names(ChoiceList::Topic, &query.topic),
            audiences: names(ChoiceList::Audience, &query.audience),
            activities: names(ChoiceList::Activity, &query.activity),
            misc_filters: filters,
            show_completed: !query.active || query.has(Filter::AllStatuses),
            kinds: Some(kinds.to_owned()),
            show_past: self.show_past,
            event_start: self.event_start,
            event_end: self.event_end,
            page: i32::try_from(self.page).unwrap_or(i32::MAX),
            result_count: i32::try_from(self.total).unwrap_or(i32::MAX),
            search_type: search_type.to_owned(),
            // As orrery logs it: the best tier, or "none" when a search with
            // words found nothing.
            tier: query
                .has_phrase()
                .then(|| self.tier.map_or("none", Tier::name).to_owned()),
            typed: self.typed.map(str::to_owned),
            fell_back: self.fell_back,
            states: (!query.states.is_empty())
                .then(|| serde_json::to_string(&query.states).ok())
                .flatten(),
        };

        tokio::spawn(async move {
            if let Err(err) = common::service::send("log.search_event", event).await {
                tracing::warn!("Failed to log search event: {err}");
            }
        });
    }
}

/// How the log names a filter: the names it has always kept for those the
/// finder offered before it took orrery's numbers, and the like for the
/// rest.
fn logged_filter(filter: Filter) -> &'static str {
    match filter {
        Filter::Online => "online",
        Filter::ClassroomMaterials => "has_classroom_materials",
        Filter::MobileApp => "has_app",
        Filter::Affiliate => "is_affiliate",
        Filter::FederallyFunded => "federally_funded",
        Filter::WithinUsa => "usa_only",
        Filter::OutsideUsa => "outside_usa",
        Filter::NationalScienceFoundation => "national_science_foundation",
        Filter::OnlyOutdoors => "exclusively_outdoors",
        Filter::Zooniverse => "zooniverse_affiliate",
        Filter::Indoors => "indoors",
        Filter::Outdoors => "outdoors",
        Filter::FromHome => "from_home",
        Filter::AnywhereAnytime => "anywhere_anytime",
        Filter::AllStatuses => "all_statuses",
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_last_page_shows_only_what_is_left() {
        check!(showing(1, 10, 1711) == "1–10 of 1,711");
        check!(showing(172, 10, 1711) == "1,711–1,711 of 1,711");
        check!(showing(1, 8, 3) == "1–3 of 3");
    }

    #[test]
    fn an_address_carries_its_parameters_encoded() {
        check!(address("/finder", &[]) == "/finder");
        check!(
            address(
                "/finder",
                &[("phrase", "rain gauge".into()), ("topic", "ocean".into())]
            ) == "/finder?phrase=rain%20gauge&topic=ocean"
        );
    }
}
