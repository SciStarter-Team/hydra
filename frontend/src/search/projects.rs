//! The Project Finder, at `/finder`, as orrery's (`src/finder/projects.rs`
//! there): the search laid out in the detail pages' look, its form
//! searching only when "Find projects" is pressed, and every filter it
//! searched with a chip that takes it away. With htmx, a search swaps in
//! the page's own `#finder-page` rather than loading the page.

use std::collections::HashMap;

use common::{message::location::Point, shared::db};
use jiff::Timestamp;
use poem::{
    IntoResponse, Request, Response, handler,
    http::StatusCode,
    web::{RealIp, Redirect},
};
use sailfish::TemplateOnce;
use sqlx::SqlitePool;

use super::{
    card::{Card, FinderCard, cards},
    inferred::{self, Inferred},
    location,
    pager::Pager,
    params::FinderParams,
    query::{Facet, Filter, FinderQuery, Sort, Tier},
    relevance::Judge,
    spelling,
    view::{Chip, ChoiceChecks, SearchLog, address},
};
use crate::{
    choice::{ChoiceList, ChoiceLists},
    component::{
        Head,
        detail_page::{PageHead, page_response},
    },
    geocode::us_states,
    llm::spending::Asker,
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

    /// As the "SciStarter Affiliates" checkbox.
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

    /// The list as what's found is counted by, when it is: ages aren't.
    fn facet(self) -> Option<Facet> {
        match self {
            Narrowing::Topics => Some(Facet::Topics),
            Narrowing::Activities => Some(Facet::Activities),
            Narrowing::Audience => None,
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
    RealIp(visitor): RealIp,
    Authenticated(user_info): Authenticated,
    device: Device,
    interaction: Interaction,
) -> poem::Result<Response> {
    let params = FinderParams::parse(req.uri().query().unwrap_or_default());
    let lists = ChoiceLists::load().await.map_err(internal)?;
    let mut query = params.page_query(&lists);

    // The form sent the search: the visitor goes on to the search its
    // words are read as, at its own address.
    if params.infer() {
        let asker = Asker::of(user_info.as_ref().map(|user| user.user_id), visitor);
        let read = inferred::read(&asker, visitor, query, &params.read_as()).await;
        let mut read_params = read.params();
        let back = params.back();
        if !back.is_empty() {
            read_params.push(("back", back));
        }
        return Ok(Redirect::see_other(address(PATH, &read_params)).into_response());
    }

    let place = location::resolve(&query.location, query.longitude, query.latitude).await;
    query.location = place.name.clone();
    query.longitude = place.longitude();
    query.latitude = place.latitude();

    // What it finds only through descriptions is judged by the words of
    // each search shown.
    let judge = Judge::of(req, user_info.as_ref().map(|user| user.user_id), visitor);
    let mut shown = query.clone().judged(&judge).await;
    let mut results = Results::of(&shown, params.page()).await.map_err(internal)?;
    // What was read from the words that finds nothing gives way to the
    // words as typed.
    let fell_back = query.inferred.is_some() && results.everything() == 0;
    if fell_back {
        shown = query.as_typed().judged(&judge).await;
        results = Results::of(&shown, params.page()).await.map_err(internal)?;
    }
    let counts = Counts::of(&shown).await.map_err(internal)?;
    let suggestions = match results.everything() {
        0 => {
            Some(Suggestions::of(&query, &shown).await.map_err(internal)?).filter(Suggestions::any)
        }
        _ => None,
    };

    if super::view::is_logged_search(req) {
        SearchLog {
            query: &shown,
            lists: &lists,
            user_id: user_info.as_ref().map(|user| user.user_id),
            device: &device,
            interaction: &interaction,
            page: results.page,
            total: results.everything(),
            tier: results.best,
            typed: query
                .inferred
                .as_ref()
                .map(|inferred| inferred.typed.as_str()),
            fell_back,
            location_type: None,
            event_start: None,
            event_end: None,
            show_past: false,
        }
        .send();
    }

    let searched = search_address(&query, results.page);
    let content = ProjectFinder {
        read: query
            .inferred
            .as_ref()
            .map(|inferred| ReadNote::new(&query, inferred, &lists, fell_back)),
        chips: chips(&shown, &lists),
        pager: Pager::new(results.page, results.total, PAGE_SIZE, |number| {
            search_address(&shown, number)
        }),
        near_me: params.near_me(),
        back: params.back(),
        page: results.page,
        total: results.total,
        cards: results.cards,
        anywhere: results.anywhere,
        suggestions,
        counts,
        lists,
        query: shown,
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

    let mut response = page_response(
        content,
        Head::default().with_geosearch(),
        head,
        PATH.to_owned(),
        user_info,
    )
    .await
    .map_err(internal)?;
    // A search swapped into the page shows its own address in the address
    // bar, where htmx would otherwise push the form's, which reads it again.
    if super::events::swapping(req.headers())
        && let Ok(searched) = poem::http::HeaderValue::from_str(&searched)
    {
        response.headers_mut().insert("HX-Push-Url", searched);
    }
    Ok(response)
}

/// What a search found: a page of it, and near a place, what can be done
/// anywhere, anytime, listed apart.
struct Results {
    page: u32,
    total: u32,
    cards: Vec<Card>,
    anywhere: Option<AnywhereGroup>,

    /// The best tier anything was found by.
    best: Option<Tier>,
}

impl Results {
    /// The `page`th page of what `query` finds ([`FinderQuery::searches`]).
    /// Near a place, what can be done anywhere, anytime is a group of its
    /// own, under what's near, on the first page. Each lists what has every
    /// word of the phrase first.
    async fn of(query: &FinderQuery, page: u32) -> Result<Results, anyhow::Error> {
        let mut searches = query.searches().into_iter();
        let main = searches.next().unwrap_or_else(|| query.clone());
        let found = main.page(page, PAGE_SIZE).await?;
        let mut best = found.tier;
        let anywhere = if let Some(group) = searches.next().filter(|_| found.page == 1) {
            let found = group.page(1, ANYWHERE_SHOWN).await?;
            best = best.into_iter().chain(found.tier).min();
            Some(AnywhereGroup {
                cards: cards(&found.hits).await?,
                total: found.total,
                address: search_address(&group, 1),
            })
            .filter(|group| group.total > 0)
        } else {
            None
        };
        Ok(Results {
            page: found.page,
            total: found.total,
            cards: cards(&found.hits).await?,
            anywhere,
            best,
        })
    }

    /// How many results it found, in both lists.
    fn everything(&self) -> u32 {
        self.total + self.anywhere.as_ref().map_or(0, |group| group.total)
    }
}

/// How many results each topic and activity would add to a search, by
/// slug ([`FinderQuery::counts`]).
struct Counts {
    topics: HashMap<String, u32>,
    activities: HashMap<String, u32>,
}

impl Counts {
    async fn of(query: &FinderQuery) -> Result<Counts, anyhow::Error> {
        Ok(Counts {
            topics: query.counts(Facet::Topics).await?,
            activities: query.counts(Facet::Activities).await?,
        })
    }

    fn of_facet(&self, facet: Facet) -> &HashMap<String, u32> {
        match facet {
            Facet::Topics => &self.topics,
            Facet::Activities => &self.activities,
        }
    }
}

/// What the page suggests when a search finds nothing at all, each only
/// when it would find something, as orrery's.
struct Suggestions {
    /// The search with its misspelt words respelled ([`spelling`]), and
    /// where it is.
    respelled: Option<(String, String)>,

    /// The search somewhere wider, and what the link to it says.
    wider: Option<(&'static str, String)>,
}

impl Suggestions {
    /// What to suggest for `shown`, which found nothing. When it's the
    /// words as typed, what was read from them (`read`) found nothing first;
    /// the words read, respelled, are tried before the words typed. A search
    /// that a distance limits is tried at any distance, and failing that,
    /// one with a place, everywhere.
    async fn of(read: &FinderQuery, shown: &FinderQuery) -> Result<Suggestions, anyhow::Error> {
        Suggestions::of_in(db(), read, shown).await
    }

    /// [`Suggestions::of`] in the database `pool`.
    async fn of_in(
        pool: &SqlitePool,
        read: &FinderQuery,
        shown: &FinderQuery,
    ) -> Result<Suggestions, anyhow::Error> {
        let mut respelled = None;
        let mut tried: Vec<FinderQuery> = Vec::new();
        for search in [read, shown] {
            let Some(phrase) = spelling::respelled(pool, &search.phrase).await? else {
                continue;
            };
            let search = FinderQuery {
                phrase: phrase.clone(),
                inferred: None,
                kept: Default::default(),
                ..search.clone()
            };
            if tried.contains(&search) {
                continue;
            }
            if search.finds_anything(pool).await? {
                respelled = Some((phrase, search_address(&search, 1)));
                break;
            }
            tried.push(search);
        }

        let any_distance = FinderQuery {
            within: None,
            kept: Default::default(),
            ..shown.clone()
        };
        let everywhere = FinderQuery {
            location: String::new(),
            longitude: None,
            latitude: None,
            ..any_distance.clone()
        };
        let widened = [
            (
                shown.within_point().is_some(),
                "Search any distance away",
                any_distance,
            ),
            (
                !shown.location.is_empty() || shown.longitude.is_some(),
                "Search everywhere",
                everywhere,
            ),
        ];
        let mut wider = None;
        for (narrower, label, search) in widened {
            if narrower && search.finds_anything(pool).await? {
                wider = Some((label, search_address(&search, 1)));
                break;
            }
        }

        Ok(Suggestions { respelled, wider })
    }

    fn any(&self) -> bool {
        self.respelled.is_some() || self.wider.is_some()
    }
}

/// What the page says of a search whose words had filters read from them:
/// what it searched for, and the way to the words as typed.
struct ReadNote {
    /// The words searched for.
    keywords: String,

    /// Where, when that was read from the words: "near Raleigh".
    nearness: String,

    /// What else was read, as its chips name it.
    added: Vec<String>,

    /// The search for all the words, without what was read from them.
    exact_address: String,

    /// Whether what was read found nothing, so the words as typed are
    /// what's shown.
    fell_back: bool,
}

impl ReadNote {
    fn new(
        query: &FinderQuery,
        inferred: &Inferred,
        lists: &ChoiceLists,
        fell_back: bool,
    ) -> ReadNote {
        let mut added: Vec<String> = inferred
            .filters
            .iter()
            .filter_map(|filter| filter_chip(*filter))
            .map(str::to_owned)
            .collect();
        let bands = lists.get(ChoiceList::Audience);
        added.extend(bands.iter().filter_map(|band| {
            inferred
                .audience
                .contains(&band.slug)
                .then(|| band.name.clone())
        }));
        added.extend(
            inferred
                .states
                .iter()
                .map(|state| state_name(state).to_owned()),
        );
        if inferred.events_left_out {
            added.push(PROJECTS_ONLY.to_owned());
        }
        if inferred.projects_left_out {
            added.push(EVENTS_ONLY.to_owned());
        }
        let nearness = if inferred.place.is_some() {
            location::Location {
                name: query.location.clone(),
                point: query
                    .longitude
                    .zip(query.latitude)
                    .map(|(longitude, latitude)| Point {
                        longitude,
                        latitude,
                    }),
            }
            .nearness()
        } else {
            String::new()
        };
        ReadNote {
            keywords: query.phrase.trim().to_owned(),
            nearness,
            added,
            exact_address: search_address(&query.as_typed(), 1),
            fell_back,
        }
    }

    /// What goes before the `at`th of what else was read, to list them:
    /// "Outdoors, Ages 6–9 and Ages 10–12".
    fn separator(&self, at: usize) -> &'static str {
        match at {
            0 => "",
            _ if at + 1 == self.added.len() => " and ",
            _ => ", ",
        }
    }
}

/// What a chip calls leaving out events, or projects.
const PROJECTS_ONLY: &str = "Projects only";
const EVENTS_ONLY: &str = "Events only";

/// What the US state `state`, a postal code, is called on its chip.
fn state_name(state: &str) -> &str {
    us_states::state(state).map_or(state, |found| found.name)
}

/// What `filter`'s chip says.
fn filter_chip(filter: Filter) -> Option<&'static str> {
    FILTER_CHOICES
        .iter()
        .find(|choice| choice.filter == filter)
        .map(|choice| choice.chip)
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

    for &state in &query.states {
        let mut without = query.clone();
        without.states.retain(|chosen| *chosen != state);
        add(state_name(state).to_owned(), without);
    }

    if let Some((_, _, within)) = query.within_point() {
        add(
            within.label(),
            FinderQuery {
                within: None,
                ..query.clone()
            },
        );
    }

    if !query.events {
        add(
            PROJECTS_ONLY.into(),
            FinderQuery {
                events: true,
                ..query.clone()
            },
        );
    }
    if !query.projects {
        add(
            EVENTS_ONLY.into(),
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

    /// What was read from the search's words, when anything was.
    read: Option<ReadNote>,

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

    /// What to try instead, when the search found nothing.
    suggestions: Option<Suggestions>,

    /// How many results choosing each topic and activity would add.
    counts: Counts,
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
                let field = ChoiceChecks::of(
                    narrowing.list(),
                    narrowing.legend(),
                    &self.lists,
                    narrowing.of(&self.query),
                );
                match narrowing.facet() {
                    Some(facet) => field.counted(self.counts.of_facet(facet)),
                    None => field,
                }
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
    /// say while it's closed: the quick filters, over it, aren't counted,
    /// nor is a distance when there's no point for it to apply to, as its
    /// chip isn't shown then.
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
            + query.states.len()
            + query
                .filters
                .iter()
                .filter(|filter| offered(filter))
                .count()
            + usize::from(!query.events)
            + usize::from(!query.active)
            + usize::from(query.within_point().is_some())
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

    /// A distance has a chip, and counts among the choices under "More
    /// filters", only where it applies: from a point.
    #[test]
    fn a_distance_shows_only_where_it_applies() {
        use crate::search::query::Within;

        let from_a_point = FinderQuery {
            longitude: Some(-78.64),
            latitude: Some(35.78),
            within: Some(Within::Miles25),
            ..FinderQuery::default()
        };
        let chips = chips(&from_a_point, &ChoiceLists::default());
        check!(chips.len() == 1);
        check!(chips[0].label == "Within 25 miles");
        check!(chips[0].address == "/finder?longitude=-78.64&latitude=35.78");

        let nowhere = FinderQuery {
            within: Some(Within::Miles25),
            ..FinderQuery::default()
        };
        check!(super::chips(&nowhere, &ChoiceLists::default()).is_empty());

        let page = |query: FinderQuery| ProjectFinder {
            query,
            read: None,
            near_me: false,
            back: String::new(),
            page: 1,
            total: 0,
            cards: Vec::new(),
            anywhere: None,
            suggestions: None,
            counts: Counts {
                topics: HashMap::new(),
                activities: HashMap::new(),
            },
            chips: Vec::new(),
            pager: None,
            lists: ChoiceLists::default(),
            geosearch_key: "",
            now: Timestamp::now(),
        };
        check!(page(from_a_point).chosen_count() == 1);
        check!(page(nowhere).chosen_count() == 0);
    }

    #[tokio::test]
    async fn a_search_that_finds_nothing_suggests_the_nearest_wider_one_that_finds_something() {
        use crate::search::{
            fixtures::{add_project, point},
            query::Within,
        };

        let pool = crate::test_db::database(None).await;
        // 69 miles from the search's point; nothing else is near it.
        add_project(
            &pool,
            "far",
            "Far Butterflies",
            &format!(
                "location_type = '{}', {}",
                crate::project::location::AT_AN_ADDRESS,
                point(1.0, 11.0)
            ),
        )
        .await;

        let within = FinderQuery {
            longitude: Some(10.0),
            latitude: Some(1.0),
            within: Some(Within::Miles10),
            ..FinderQuery::default()
        };
        let suggested = Suggestions::of_in(&pool, &within, &within).await.unwrap();
        check!(suggested.respelled == None);
        let (label, address) = suggested.wider.unwrap();
        check!(label == "Search any distance away");
        check!(!address.contains("within"));
        check!(address.contains("longitude"));

        // Misspelt and too narrow: both are offered, each finding it.
        let misspelt = FinderQuery {
            phrase: "butterflis".into(),
            ..within.clone()
        };
        let suggested = Suggestions::of_in(&pool, &misspelt, &misspelt)
            .await
            .unwrap();
        check!(
            suggested
                .respelled
                .as_ref()
                .map(|(phrase, _)| phrase.as_str())
                == None
        );
        let spelt_far = FinderQuery {
            within: None,
            ..misspelt.clone()
        };
        let suggested = Suggestions::of_in(&pool, &spelt_far, &spelt_far)
            .await
            .unwrap();
        let (phrase, address) = suggested.respelled.unwrap();
        check!(phrase == "butterflies");
        check!(address.contains("phrase=butterflies"));

        // In Vermont, where nothing is, everywhere finds it.
        let in_vermont = FinderQuery {
            location: "Vermont".into(),
            ..FinderQuery::default()
        };
        let suggested = Suggestions::of_in(&pool, &in_vermont, &in_vermont)
            .await
            .unwrap();
        let (label, address) = suggested.wider.unwrap();
        check!(label == "Search everywhere");
        check!(!address.contains("location"));

        // Anywhere at all, there's nothing wider to try.
        let nowhere = FinderQuery {
            phrase: "zzzz".into(),
            ..FinderQuery::default()
        };
        let suggested = Suggestions::of_in(&pool, &nowhere, &nowhere).await.unwrap();
        check!(suggested.wider == None);
        check!(!suggested.any());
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
