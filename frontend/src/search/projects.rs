//! The Project Finder, at `/finder`, as orrery's (`src/finder/projects.rs`
//! there): the search laid out in the detail pages' look, its form
//! searching only when "Find projects" is pressed, and every filter it
//! searched with a chip that takes it away. With htmx, a search swaps in
//! the page's own `#finder-page` rather than loading the page.

use jiff::Timestamp;
use poem::{Request, Response, handler, http::StatusCode};
use sailfish::TemplateOnce;

use super::{
    card::{Card, FinderCard, cards},
    location,
    pager::Pager,
    params::FinderParams,
    query::{Filter, FinderQuery, Sort},
    view::{Chip, ChoiceChecks, SearchLog, address},
};
use crate::{
    choice::{ChoiceList, ChoiceLists},
    component::{
        Head,
        detail_page::{PageHead, page_response},
    },
    middleware::{
        analytics::{Device, Interaction},
        authorization::Authenticated,
    },
    project::field::sustainable_development_goal,
};

/// Where the finder is.
pub const PATH: &str = "/finder";

/// How many projects make a page: twelve fill every row of the grid, in
/// one, two or three columns.
pub const PAGE_SIZE: u32 = 12;

/// How many of the projects that can be done anywhere, anytime a search
/// near a place shows under what's near: a row of cards.
const ANYWHERE_SHOWN: u32 = 3;

/// The projects that can be done anywhere, anytime, listed apart from what
/// a search near a place finds, so they neither crowd out what's near nor
/// go missing: the first few, and the way to them all.
struct AnywhereGroup {
    cards: Vec<Card>,
    total: u32,

    /// The search for them all.
    address: String,
}

/// Where the form puts a filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FilterGroup {
    /// Over the rest, under "Quick filters", for what people most often
    /// look for.
    Quick,

    /// Under "Only projects that…".
    Only,

    /// Under "Where they take place", one at a time.
    Where,

    /// As the "Credit my participation" checkbox.
    Affiliate,

    /// Nowhere: an address can still ask for it, and gets its chip.
    Unlisted,
}

/// How a filter is offered, and named on its chip.
struct FilterChoice {
    filter: Filter,
    label: &'static str,
    chip: &'static str,
    group: FilterGroup,
}

/// Every filter, in the order the form offers them and their chips follow
/// the Affiliate's.
const FILTER_CHOICES: &[FilterChoice] = &[
    FilterChoice {
        filter: Filter::FromHome,
        label: "From home",
        chip: "From home",
        group: FilterGroup::Quick,
    },
    FilterChoice {
        filter: Filter::Indoors,
        label: "Indoors",
        chip: "Indoors",
        group: FilterGroup::Quick,
    },
    FilterChoice {
        filter: Filter::Outdoors,
        label: "Outdoors",
        chip: "Outdoors",
        group: FilterGroup::Quick,
    },
    FilterChoice {
        filter: Filter::AnywhereAnytime,
        label: "Anywhere, anytime",
        chip: "Anywhere, anytime",
        group: FilterGroup::Quick,
    },
    FilterChoice {
        filter: Filter::Online,
        label: "can be done virtually",
        chip: "Virtual",
        group: FilterGroup::Only,
    },
    FilterChoice {
        filter: Filter::ClassroomMaterials,
        label: "have classroom materials",
        chip: "Classroom materials",
        group: FilterGroup::Only,
    },
    FilterChoice {
        filter: Filter::MobileApp,
        label: "use a smartphone or tablet app",
        chip: "Smartphone or tablet app",
        group: FilterGroup::Only,
    },
    FilterChoice {
        filter: Filter::Affiliate,
        label: "are SciStarter affiliates",
        chip: "SciStarter Affiliates",
        group: FilterGroup::Affiliate,
    },
    FilterChoice {
        filter: Filter::WithinUsa,
        label: "are within the USA",
        chip: "In the USA",
        group: FilterGroup::Where,
    },
    FilterChoice {
        filter: Filter::OutsideUsa,
        label: "are outside the USA",
        chip: "Outside the USA",
        group: FilterGroup::Where,
    },
    FilterChoice {
        filter: Filter::OnlyOutdoors,
        label: "exclusively outdoors",
        chip: "Exclusively outdoors",
        group: FilterGroup::Only,
    },
    FilterChoice {
        filter: Filter::Zooniverse,
        label: "are Zooniverse affiliates",
        chip: "Zooniverse affiliates",
        group: FilterGroup::Only,
    },
    FilterChoice {
        filter: Filter::FederallyFunded,
        label: "are U.S. federally funded",
        chip: "U.S. federally funded",
        group: FilterGroup::Unlisted,
    },
    FilterChoice {
        filter: Filter::NationalScienceFoundation,
        label: "are National Science Foundation projects",
        chip: "National Science Foundation",
        group: FilterGroup::Unlisted,
    },
    FilterChoice {
        filter: Filter::AllStatuses,
        label: "have any status",
        chip: "Any status",
        group: FilterGroup::Unlisted,
    },
];

/// The filters the form offers in `group`.
fn offered_filters(group: FilterGroup) -> impl Iterator<Item = &'static FilterChoice> {
    FILTER_CHOICES
        .iter()
        .filter(move |choice| choice.group == group)
}

/// The lists of values a search can narrow by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Narrowing {
    Topics,
    Activities,
    Audience,
}

impl Narrowing {
    /// In the order the form offers them.
    const ALL: [Narrowing; 3] = [
        Narrowing::Topics,
        Narrowing::Activities,
        Narrowing::Audience,
    ];

    fn list(self) -> ChoiceList {
        match self {
            Narrowing::Topics => ChoiceList::Topic,
            Narrowing::Activities => ChoiceList::Activity,
            Narrowing::Audience => ChoiceList::Audience,
        }
    }

    fn legend(self) -> &'static str {
        match self {
            Narrowing::Topics => "Topics",
            Narrowing::Activities => "Activities",
            Narrowing::Audience => "Ages",
        }
    }

    /// The slugs a search narrows by.
    fn of(self, query: &FinderQuery) -> &Vec<String> {
        match self {
            Narrowing::Topics => &query.topic,
            Narrowing::Activities => &query.activity,
            Narrowing::Audience => &query.audience,
        }
    }

    fn of_mut(self, query: &mut FinderQuery) -> &mut Vec<String> {
        match self {
            Narrowing::Topics => &mut query.topic,
            Narrowing::Activities => &mut query.activity,
            Narrowing::Audience => &mut query.audience,
        }
    }
}

/// The Project Finder page.
#[handler]
pub async fn project_finder(
    req: &Request,
    Authenticated(user_info): Authenticated,
    device: Device,
    interaction: Interaction,
) -> poem::Result<Response> {
    let params = FinderParams::parse(req.uri().query().unwrap_or_default());
    let lists = ChoiceLists::load().await.map_err(internal)?;
    let mut query = params.page_query(&lists);

    let place = location::resolve(&query.location, query.longitude, query.latitude).await;
    query.location = place.name.clone();
    query.longitude = place.longitude();
    query.latitude = place.latitude();

    // Near a place, what can be done anywhere, anytime is a group of its
    // own, under what's near, on the first page.
    let grouped = query.is_placed() && !query.has(Filter::AnywhereAnytime);
    let found = FinderQuery {
        leave_out_anywhere_anytime: grouped,
        ..query.clone()
    }
    .page(params.page(), PAGE_SIZE)
    .await
    .map_err(internal)?;
    let cards = cards(&found.hits).await.map_err(internal)?;
    let anywhere = if grouped && found.page == 1 {
        let group = query.anywhere_anytime();
        let found = group.page(1, ANYWHERE_SHOWN).await.map_err(internal)?;
        Some(AnywhereGroup {
            cards: crate::search::card::cards(&found.hits)
                .await
                .map_err(internal)?,
            total: found.total,
            address: search_address(&group, 1),
        })
        .filter(|group| group.total > 0)
    } else {
        None
    };

    let swapping = req.headers().contains_key("HX-Request");
    if !swapping {
        SearchLog {
            query: &query,
            lists: &lists,
            user_id: user_info.as_ref().map(|user| user.user_id),
            device: &device,
            interaction: &interaction,
            page: found.page,
            total: found.total,
            location_type: None,
            event_start: None,
            event_end: None,
            show_past: false,
        }
        .send();
    }

    let content = ProjectFinder {
        chips: chips(&query, &lists),
        pager: Pager::new(found.page, found.total, PAGE_SIZE, |number| {
            search_address(&query, number)
        }),
        near_me: params.near_me(),
        back: params.back(),
        page: found.page,
        total: found.total,
        cards,
        anywhere,
        lists,
        query,
        geosearch_key: env!("GEOSEARCH_KEY"),
        now: Timestamp::now(),
    };
    let head = PageHead {
        title: "Project Finder".to_owned(),
        description: "Find citizen science projects and events to take part in, by \
                      topic, place and activity."
            .to_owned(),
        image: String::new(),
        canonical: format!("https://{}{PATH}", env!("DOMAIN")),
        markdown: None,
        structured_data: None,
        indexable: true,
    };

    page_response(
        content,
        Head::default().with_geosearch(),
        head,
        PATH.to_owned(),
        user_info,
    )
    .await
    .map_err(internal)
}

fn internal(e: impl std::fmt::Display) -> poem::Error {
    poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR)
}

/// Where the search `query` is.
pub fn finder_address(query: &FinderQuery) -> String {
    search_address(query, 1)
}

/// Where the search for what `name` names as `value` is: `topic` and a
/// topic, `filters` and a filter's number, `phrase` and words.
pub fn finder_link(name: &str, value: &str) -> String {
    address(PATH, &[(name, value.to_owned())])
}

/// Where the search for what `filter` narrows to is.
pub fn filter_path(filter: Filter) -> String {
    finder_link("filters", &filter.code().to_string())
}

/// Where page `page` of the search is.
fn search_address(query: &FinderQuery, page: u32) -> String {
    let mut params = query.params();
    if page > 1 {
        params.push(("page", page.to_string()));
    }
    address(PATH, &params)
}

/// A chip for each filter `query` searched with, the Affiliate filter's
/// first: those the form offers, in its order, then the rest.
fn chips(query: &FinderQuery, lists: &ChoiceLists) -> Vec<Chip> {
    let mut chips = Vec::new();
    let mut add = |label: String, without: FinderQuery| {
        chips.push(Chip {
            label,
            address: search_address(&without, 1),
        });
    };

    let filters = offered_filters(FilterGroup::Affiliate).chain(
        FILTER_CHOICES
            .iter()
            .filter(|choice| choice.group != FilterGroup::Affiliate),
    );
    for choice in filters {
        if query.has(choice.filter) {
            let mut without = query.clone();
            without.filters.retain(|filter| *filter != choice.filter);
            add(choice.chip.to_owned(), without);
        }
    }

    for narrowing in Narrowing::ALL {
        for slug in narrowing.of(query) {
            let values = lists.get(narrowing.list());
            let Some(value) = values.iter().find(|value| value.slug == *slug) else {
                continue;
            };
            let mut without = query.clone();
            narrowing.of_mut(&mut without).retain(|other| other != slug);
            add(value.name.clone(), without);
        }
    }

    if !query.events {
        add(
            "Projects only".into(),
            FinderQuery {
                events: true,
                ..query.clone()
            },
        );
    }
    if !query.projects {
        add(
            "Events only".into(),
            FinderQuery {
                projects: true,
                ..query.clone()
            },
        );
    }
    if !query.active {
        add(
            "Including completed projects".into(),
            FinderQuery {
                active: true,
                ..query.clone()
            },
        );
    }
    if !query.tag.is_empty() {
        add(
            format!("Tag: {}", query.tag),
            FinderQuery {
                tag: String::new(),
                ..query.clone()
            },
        );
    }
    if !query.sdg.is_empty() {
        add(
            sustainable_development_goal(&query.sdg)
                .unwrap_or(&query.sdg)
                .to_owned(),
            FinderQuery {
                sdg: String::new(),
                ..query.clone()
            },
        );
    }

    chips
}

#[derive(TemplateOnce)]
#[template(path = "finder/projects.stpl.html")]
struct ProjectFinder {
    /// The search the results were found with.
    query: FinderQuery,

    /// Whether the visitor came asking for what's near them, which the
    /// page asks their device for.
    near_me: bool,

    /// Where the visitor came from, when the page links back there.
    back: String,

    page: u32,
    total: u32,
    cards: Vec<Card>,

    /// Near a place, what can be done anywhere, anytime.
    anywhere: Option<AnywhereGroup>,
    chips: Vec<Chip>,
    pager: Option<Pager>,
    lists: ChoiceLists,
    geosearch_key: &'static str,
    now: Timestamp,
}

impl ProjectFinder {
    /// The lists the form offers to narrow by.
    fn choice_fields(&self) -> Vec<ChoiceChecks<'_>> {
        Narrowing::ALL
            .into_iter()
            .map(|narrowing| {
                ChoiceChecks::of(
                    narrowing.list(),
                    narrowing.legend(),
                    &self.lists,
                    narrowing.of(&self.query),
                )
            })
            .filter(|field| !field.offered.is_empty())
            .collect()
    }

    /// The filter chosen under "Where they take place", if one is.
    fn place_filter(&self) -> Option<Filter> {
        offered_filters(FilterGroup::Where)
            .map(|choice| choice.filter)
            .find(|filter| self.query.has(*filter))
    }

    /// The filters the search has that the form doesn't offer, which it
    /// keeps as they are.
    fn unlisted_filters(&self) -> Vec<Filter> {
        offered_filters(FilterGroup::Unlisted)
            .map(|choice| choice.filter)
            .filter(|filter| self.query.has(*filter))
            .collect()
    }

    /// How many choices are made under "More filters", for its button to
    /// say while it's closed: the quick filters, over it, aren't counted.
    fn chosen_count(&self) -> usize {
        let query = &self.query;
        let offered = |filter: &Filter| {
            FILTER_CHOICES.iter().any(|choice| {
                choice.filter == *filter
                    && !matches!(choice.group, FilterGroup::Unlisted | FilterGroup::Quick)
            })
        };
        query.topic.len()
            + query.activity.len()
            + query.audience.len()
            + query
                .filters
                .iter()
                .filter(|filter| offered(filter))
                .count()
            + usize::from(!query.events)
            + usize::from(!query.active)
    }

    /// Whether the visitor can change the order the results are in: not
    /// when they're ranked by how near they are.
    fn sortable(&self) -> bool {
        self.query.location.is_empty()
    }

    /// Where the search is, its results in `sort`'s order.
    fn sorted_address(&self, sort: Sort) -> String {
        search_address(
            &FinderQuery {
                sort,
                ..self.query.clone()
            },
            1,
        )
    }

    /// Where the search is without its filters: the words, the place and
    /// the order kept. (Orrery's drops the order, so that clearing the
    /// filters of a search by best match lists newest first.)
    fn unfiltered_address(&self) -> String {
        search_address(
            &FinderQuery {
                phrase: self.query.phrase.clone(),
                location: self.query.location.clone(),
                longitude: self.query.longitude,
                latitude: self.query.latitude,
                sort: self.query.sort,
                ..FinderQuery::default()
            },
            1,
        )
    }

    /// Where the search is without the Affiliate filter.
    fn without_affiliate_address(&self) -> String {
        let mut without = self.query.clone();
        without
            .filters
            .retain(|filter| *filter != Filter::Affiliate);
        search_address(&without, 1)
    }

    /// The results' cards, each told apart by its place on the page.
    fn finder_cards(&self) -> impl Iterator<Item = FinderCard<'_>> {
        self.cards
            .iter()
            .enumerate()
            .map(|(index, card)| FinderCard {
                card,
                index,
                in_event_finder: false,
                from: self.now,
            })
    }

    /// The anywhere, anytime group's cards, each told apart from the
    /// results' by its place after them.
    fn anywhere_cards<'a>(
        &'a self,
        group: &'a AnywhereGroup,
    ) -> impl Iterator<Item = FinderCard<'a>> {
        group
            .cards
            .iter()
            .enumerate()
            .map(|(index, card)| FinderCard {
                card,
                index: self.cards.len() + index,
                in_event_finder: false,
                from: self.now,
            })
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::choice::ChoiceValue;

    #[test]
    fn a_goals_chip_names_it() {
        let query = FinderQuery {
            sdg: "SDG_13".into(),
            ..FinderQuery::default()
        };
        let chips = chips(&query, &ChoiceLists::default());
        check!(chips.len() == 1);
        check!(chips[0].label == "Climate Action");
        check!(chips[0].address == "/finder");
    }

    #[test]
    fn every_filter_is_offered_or_named_once() {
        for filter in Filter::ALL {
            check!(
                FILTER_CHOICES
                    .iter()
                    .filter(|choice| choice.filter == filter)
                    .count()
                    == 1,
                "{filter:?}"
            );
        }
    }

    #[test]
    fn a_chip_takes_away_only_its_own_filter() {
        let query = FinderQuery {
            phrase: "bird".into(),
            filters: vec![Filter::Online, Filter::Affiliate],
            events: false,
            // The page's usual order for a phrase.
            sort: Sort::Phrase,
            ..FinderQuery::default()
        };
        let chips = chips(&query, &ChoiceLists::default());

        let labels: Vec<&str> = chips.iter().map(|chip| chip.label.as_str()).collect();
        check!(labels == vec!["SciStarter Affiliates", "Virtual", "Projects only"]);
        check!(chips[0].address == "/finder?phrase=bird&filters=1&events=false");
        check!(chips[2].address == "/finder?phrase=bird&filters=1&filters=4");
    }

    #[test]
    fn a_choice_chip_names_its_value() {
        let lists = ChoiceLists::of([ChoiceValue {
            list: ChoiceList::Topic,
            slug: "ocean".into(),
            name: "Ocean".into(),
            position: 1,
            orrery_id: Some(12),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        }]);
        let query = FinderQuery {
            topic: vec!["ocean".into(), "gone".into()],
            ..FinderQuery::default()
        };
        let chips = chips(&query, &lists);
        check!(chips.len() == 1);
        check!(chips[0].label == "Ocean");
        check!(chips[0].address == "/finder?topic=gone");
    }
}
