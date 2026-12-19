use assert2::check;
use jiff::civil::date;
use sqlx::SqlitePool;

use super::*;
use crate::{
    search::fixtures::{add_event, falls_in, point, square},
    test_db::database,
};

fn lists() -> ChoiceLists {
    ChoiceLists::of([
        ChoiceValue {
            list: ChoiceList::EventFormat,
            slug: "bioblitz".into(),
            name: "Bioblitz".into(),
            position: 1,
            orrery_id: Some(7),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        },
        ChoiceValue {
            list: ChoiceList::EventFormat,
            slug: "online".into(),
            name: "Online".into(),
            position: 2,
            orrery_id: Some(405),
            deprecated: Some(common::timestring::TimeString::now()),
            age_from: None,
            audience_kind: None,
            other: false,
        },
        ChoiceValue {
            list: ChoiceList::EventFormat,
            slug: "webinar".into(),
            name: "Webinar".into(),
            position: 3,
            orrery_id: Some(11),
            deprecated: Some(common::timestring::TimeString::now()),
            age_from: None,
            audience_kind: None,
            other: false,
        },
        ChoiceValue {
            list: ChoiceList::EventVenue,
            slug: "park".into(),
            name: "Park".into(),
            position: 1,
            orrery_id: Some(9),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        },
        ChoiceValue {
            list: ChoiceList::Audience,
            slug: "ages-13-17".into(),
            name: "Teens (13-17)".into(),
            position: 1,
            orrery_id: Some(113),
            deprecated: None,
            age_from: Some(13),
            audience_kind: None,
            other: false,
        },
        ChoiceValue {
            list: ChoiceList::Topic,
            slug: "birds".into(),
            name: "Birds".into(),
            position: 1,
            orrery_id: Some(3),
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        },
    ])
}

fn search(query: &str) -> EventSearch {
    EventSearch::of(&FinderParams::parse(query), &lists())
}

/// The words are read trimmed and written back, and kept when the filters
/// are cleared, as the Project Finder keeps its words; they're no chip.
#[test]
fn the_words_are_kept_but_not_a_filter() {
    let given = search("phrase=++owls+&who=everyone&format=bioblitz");
    check!(given.phrase == "owls");
    check!(search_address(&given, 1).starts_with("/events?phrase=owls&"));
    check!(given.unfiltered_address() == "/events?phrase=owls");
    check!(
        chips(&given, &lists())
            .iter()
            .all(|chip| chip.address.contains("phrase=owls"))
    );
    check!(
        chips(&given, &lists())
            .iter()
            .all(|chip| !chip.label.contains("owls"))
    );
}

#[test]
fn the_opening_search_needs_no_parameters() {
    let opening = search("");
    check!(
        opening
            == EventSearch {
                zone: DEFAULT_ZONE.into(),
                ..EventSearch::default()
            }
    );
    check!(opening.params().is_empty());
    check!(opening.whereabouts == Whereabouts::NearMe);
    check!(chips(&opening, &lists()).is_empty());
}

#[test]
fn the_vue_finders_online_is_only_what_is_online() {
    for (query, whereabouts) in [
        ("online=true", Whereabouts::Online),
        ("online", Whereabouts::Online),
        ("where=near&online=1", Whereabouts::NearMe),
        ("where=any&online=1", Whereabouts::AllLocations),
    ] {
        check!(search(query).whereabouts == whereabouts, "{query}");
    }
}

#[test]
fn virtual_events_come_last() {
    let sections = |query: &str| search(query).sections();
    check!(sections("") == [Section::Held, Section::Anywhere, Section::Virtual]);
    check!(sections("where=any") == sections(""));
    check!(sections("where=online") == [Section::Virtual]);
}

#[test]
fn one_list_can_be_asked_for_whole() {
    check!(search("").only == None);
    check!(search("list=dragons").only == None);
    check!(search("list=virtual").only == Some(Section::Virtual));

    // A search of only what's online has one list, and the map none.
    check!(search("where=online&list=in-person").only == None);
    check!(search("list=virtual&map=").only == None);

    for query in [
        "list=in-person",
        "list=anywhere&format=bioblitz",
        "where=any&list=virtual",
        "where=online",
    ] {
        let given = search(query);
        check!(search_address(&given, 1) == format!("{PATH}?{query}"));
        check!(given.sections().len() == 1, "{query}");
    }
    check!(search("").sections().len() == 3);

    let given = search("list=virtual");
    check!(given.shown_address(Display::Map) == format!("{PATH}?map="));
    check!(
        search_address(&given.in_person_everywhere(), 1)
            == format!("{PATH}?where=any&list=in-person")
    );
    check!(
        search_address(&search("map=").in_person_everywhere(), 1)
            == format!("{PATH}?where=any&map=")
    );
}

#[test]
fn the_page_and_its_lists_are_called_by_where_they_look() {
    let called = |query: &str| {
        let given = search(query);
        (given.heading(), given.title(Section::Held))
    };
    let expected = |heading: &str, title| (heading.to_owned(), title);

    check!(called(NEAR_RALEIGH) == expected("Events near Raleigh", "Nearby events"));
    check!(called("where=place&location=Ohio") == expected("Events in Ohio", "In-person events"));
    for query in ["", "where=place&location=Atlantis", "where=any"] {
        check!(
            called(query) == expected("Events in all locations", "In-person events"),
            "{query}"
        );
    }
    check!(called("where=online").0 == "Virtual events");

    let short = |query: &str| {
        let given = search(query);
        given
            .sections()
            .into_iter()
            .map(|section| given.short_title(section))
            .collect::<Vec<_>>()
    };
    check!(short(NEAR_RALEIGH) == ["Nearby", "In person, wherever you are", "Virtual"]);
    for query in ["where=place&location=Ohio", "where=any"] {
        check!(
            short(query) == ["In person", "In person, wherever you are", "Virtual"],
            "{query}"
        );
    }
}

#[test]
fn a_list_leads_to_the_whole_of_it() {
    let listing: Listing<Hit> = Listing {
        section: Section::Virtual,
        title: "Virtual events",
        short_title: "Virtual",
        total: 1100,
        events: Vec::new(),
        more: None,
    };
    check!(listing.see_all() == "See all 1,100 virtual events");
}

#[test]
fn a_filter_taken_away_goes_back_to_what_the_page_opens_with() {
    let chips: Vec<(String, String)> =
        chips(&search("where=place&location=Ohio&list=virtual"), &lists())
            .into_iter()
            .map(|chip| (chip.label, chip.address))
            .collect();
    check!(chips == [("In Ohio".to_owned(), format!("{PATH}?list=virtual"))]);
}

#[test]
fn a_list_shown_whole_leads_back_to_the_rest_of_the_search() {
    let given = search("list=anywhere&when=today");
    check!(given.shown_address(Display::Cards) == format!("{PATH}?when=today"));

    // Which list it is isn't a filter to take away.
    let labels: Vec<String> = chips(&given, &lists())
        .into_iter()
        .map(|chip| chip.label)
        .collect();
    check!(labels == ["Today"]);
}

#[test]
fn only_somebody_who_may_see_the_answer_is_looked_for() {
    check!(somebody_asked(RequestKind::Click));
    check!(somebody_asked(RequestKind::Prefetch));
    check!(!somebody_asked(RequestKind::Automated));
    check!(!somebody_asked(RequestKind::Probe));
}

#[test]
fn a_search_reads_back_from_its_parameters() {
    let given = search(
        "where=place&location=Raleigh&longitude=-78.6&latitude=35.8&list=virtual&when=2027-04\
         &tz=America/New_York&format=bioblitz&venue=park&tag=csm",
    );
    check!(given.whereabouts == Whereabouts::AtPlace);
    check!(given.only == Some(Section::Virtual));
    check!(given.types.len() == 2);

    let address = search_address(&given, 1);
    let (_, query) = address.split_once('?').unwrap();
    check!(search(query) == given);

    let map = search("where=any&map");
    check!(map.display == Display::Map);
    check!(search_address(&map, 1) == format!("{PATH}?where=any&map="));
}

#[test]
fn orrerys_addresses_still_ask_for_the_same() {
    let online = search("online&type=Bioblitz&type=9");
    check!(online.whereabouts == Whereabouts::Online);
    check!(
        online.types
            == vec![
                EventType {
                    list: ChoiceList::EventFormat,
                    slug: "bioblitz".into()
                },
                EventType {
                    list: ChoiceList::EventVenue,
                    slug: "park".into()
                },
            ]
    );

    let place = search("place=Yosemite");
    check!(place.whereabouts == Whereabouts::AtPlace);
    check!(place.location.name == "Yosemite");
}

#[test]
fn in_person_anywhere_lists_everything_but_the_virtual() {
    let given = search("where=in-person");
    check!(given.whereabouts == Whereabouts::InPerson);
    check!(given.sections() == vec![Section::Held, Section::Anywhere]);
    check!(given.heading() == "In-person events in all locations");
    check!(search_address(&given, 1) == format!("{PATH}?where=in-person"));
    check!(chips(&given, &lists())[0].label == "In person anywhere");

    check!(search("where=in-person&list=in-person").sections() == vec![Section::Held]);
    check!(
        search("where=in-person&list=virtual").sections() == vec![Section::Held, Section::Anywhere]
    );
}

#[test]
fn the_days_chosen_read_back_from_the_address() {
    let given = search("when=dates&from=2027-04-10&to=2027-04-03");
    check!(search_address(&given, 1) == format!("{PATH}?when=dates&from=2027-04-03&to=2027-04-10"));
    check!(chips(&given, &lists())[0].label == "Apr 3 – 10, 2027");
}

/// Links made before orrery's core 0320 merged some event types into
/// others ask for the ones they became, once each.
#[test]
fn a_merged_type_asks_for_the_type_it_became() {
    let lists = ChoiceLists::of([
        ChoiceValue::sample(
            ChoiceList::EventFormat,
            "nature-monitoring",
            "Hands-on activities",
            Some(404),
        ),
        ChoiceValue::sample(
            ChoiceList::EventFormat,
            "bioblitz",
            "BioBlitz / Field Event",
            Some(187),
        ),
        ChoiceValue::sample(
            ChoiceList::EventProgram,
            "scistarter-library-network",
            "Library events",
            Some(462),
        ),
        ChoiceValue::sample(ChoiceList::EventVenue, "library", "Library", Some(406)),
    ]);
    let search = |query| EventSearch::of(&FinderParams::parse(query), &lists);
    let wanted = vec![
        EventType {
            list: ChoiceList::EventFormat,
            slug: "nature-monitoring".into(),
        },
        EventType {
            list: ChoiceList::EventProgram,
            slug: "scistarter-library-network".into(),
        },
    ];
    check!(search("type=187&type=404&type=406").types == wanted);
    check!(
        search("format=bioblitz&venue=library&program=scistarter-library-network").types == wanted
    );
}

#[test]
fn topics_are_searched_by_slug_name_or_orrery_id_and_ages_not_at_all() {
    for topic in ["birds", "Birds", "3"] {
        check!(search(&format!("topic={topic}")).topics == ["birds"]);
    }

    // An old address's ages are let go: an event's aren't searched by.
    let given = search("topic=3&audience=adults&audience=ages-13-17");
    check!(search_address(&given, 1) == "/events?topic=birds");

    let chips = chips(&given, &lists());
    check!(chips.len() == 1);
    check!(chips[0].label == "Birds");
    check!(chips[0].address == "/events");
}

#[test]
fn days_are_the_visitors() {
    // Still the 1st in New York.
    let now: Timestamp = "2026-12-02T03:00:00Z".parse().unwrap();
    let at = |time: &str| time.parse::<Timestamp>().unwrap();

    // What's over today isn't searched.
    check!(
        search("when=today&tz=America/New_York").span(now)
            == Span {
                from: now,
                days: Some(WantedDays {
                    first: date(2026, 12, 1),
                    last: date(2026, 12, 1),
                    until: at("2026-12-02T05:00:00Z")
                })
            }
    );
    check!(
        search("when=tomorrow&tz=America/New_York").span(now)
            == Span {
                from: at("2026-12-02T05:00:00Z"),
                days: Some(WantedDays {
                    first: date(2026, 12, 2),
                    last: date(2026, 12, 2),
                    until: at("2026-12-03T05:00:00Z")
                })
            }
    );

    let unknown = search("tz=Nowhere/Special");
    check!(unknown.zone == DEFAULT_ZONE);
    check!(
        unknown.span(now)
            == Span {
                from: now,
                days: None
            }
    );
}

#[test]
fn a_place_that_cant_be_found_narrows_nothing_and_says_so() {
    let atlantis = search("where=place&location=Atlantis");
    check!(atlantis.area() == None);
    check!(atlantis.place_unknown());

    let ohio = search("where=place&location=Ohio");
    check!(matches!(ohio.area(), Some(Area::State(_))));
    check!(!ohio.place_unknown());
}

#[test]
fn a_chip_says_the_choice_and_takes_it_away() {
    let weekend = search("where=any&when=this-weekend");
    let labels: Vec<String> = chips(&weekend, &lists())
        .into_iter()
        .map(|chip| chip.label)
        .collect();
    check!(labels == ["All locations", "This weekend"]);

    let given = search("when=2027-04&tz=America/New_York&format=bioblitz");
    let chips = chips(&given, &lists());
    let labels: Vec<&str> = chips.iter().map(|chip| chip.label.as_str()).collect();
    check!(labels == ["April 2027", "Bioblitz"]);
    check!(chips[0].address == "/events?format=bioblitz");

    // The place, the days, the types, the topics, who may come, then the
    // tag; ages asked for have no chip, since they aren't searched by.
    let all = search(
        "tag=owls&who=everyone&audience=ages-13-17&topic=birds&format=bioblitz&when=this-weekend&where=any",
    );
    let labels: Vec<String> = super::chips(&all, &lists())
        .into_iter()
        .map(|chip| chip.label)
        .collect();
    check!(
        labels
            == [
                "All locations",
                "This weekend",
                "Bioblitz",
                "Birds",
                "Open to everyone",
                "Tag: owls"
            ]
    );

    // Neither the retired type Online nor the kind of venue is offered.
    let offered = type_groups(&lists(), &search(""))
        .into_iter()
        .flat_map(|group| group.offered)
        .map(|(_, name)| name)
        .collect::<Vec<_>>();
    check!(offered == ["Bioblitz"]);
}

/// A link that still asks for the retired type Online, by slug, orrery's id
/// or name, asks for virtual events, unless it says where; it's never a
/// type searched for.
#[test]
fn the_retired_online_type_asks_for_virtual_events() {
    for query in [
        "format=online&format=bioblitz",
        "type=405&format=bioblitz",
        "type=Online&format=bioblitz",
    ] {
        let given = search(query);
        check!(given.whereabouts == Whereabouts::Online, "{query}");
        check!(
            given.types
                == [EventType {
                    list: ChoiceList::EventFormat,
                    slug: "bioblitz".into(),
                }],
            "{query}"
        );
    }

    let given = search("type=405&where=any");
    check!(given.whereabouts == Whereabouts::AllLocations);
    check!(given.types.is_empty());
}

/// The slugs of the events in one of a search's lists from now, in order.
async fn in_section(pool: &SqlitePool, search: &EventSearch, section: Section) -> Vec<String> {
    let span = search.span(Timestamp::now());
    let slugs: Vec<String> = search
        .page_in(pool, section, 1, PAGE_SIZE, span)
        .await
        .unwrap()
        .into_iter()
        .map(|hit| hit.slug)
        .collect();
    let (count, _) = search.count_in(pool, section, span).await.unwrap();
    check!(count as usize == slugs.len());
    slugs
}

/// The slugs of the events in the first of a search's lists.
async fn listed(pool: &SqlitePool, search: &EventSearch) -> Vec<String> {
    in_section(pool, search, search.sections()[0]).await
}

/// The slugs of the events in each of a search's lists.
async fn listings(pool: &SqlitePool, search: &EventSearch) -> [Vec<String>; 3] {
    [
        in_section(pool, search, Section::Held).await,
        in_section(pool, search, Section::Virtual).await,
        in_section(pool, search, Section::Anywhere).await,
    ]
}

#[tokio::test]
async fn the_soonest_come_first_and_the_past_not_at_all() {
    let pool = database(None).await;
    add_event(&pool, "later", "Later", 5, "").await;
    add_event(&pool, "sooner", "Sooner", 1, "").await;
    add_event(&pool, "over", "Over", -3, "").await;

    check!(listed(&pool, &search("")).await == ["sooner", "later"]);
}

/// Words narrow the events as the Project Finder's narrow its events: as
/// whole words, the search's being finished, every word or at least half of them,
/// each event listed by the best of those it reaches first, and then soonest
/// first.
#[tokio::test]
async fn words_narrow_the_events_listed_by_their_best_tier_first() {
    let pool = database(None).await;
    add_event(&pool, "prowl", "Owl Prowl", 5, "").await;
    add_event(&pool, "walk", "Owl Walk", 1, "").await;
    add_event(&pool, "count", "Pollinator Count", 2, "").await;
    add_event(&pool, "bowling", "Bowling Night", 3, "").await;

    let shown = |found: Found| -> Vec<String> {
        found
            .listings
            .into_iter()
            .flat_map(|listing| listing.events)
            .map(|hit| hit.slug)
            .collect()
    };
    check!(shown(found(&pool, &search("phrase=owls")).await) == ["walk", "prowl"]);
    check!(found(&pool, &search("phrase=pollin")).await.total == 0);
    check!(found(&pool, &search("phrase=heron")).await.total == 0);

    // What has every word first, sooner or not; then what has half.
    let all = found(&pool, &search("phrase=owl+prowl")).await;
    check!(all.tier == Some(Tier::All));
    let tiers: Vec<_> = all
        .listings
        .iter()
        .flat_map(|listing| &listing.events)
        .map(|hit| (hit.slug.as_str(), hit.tier))
        .collect();
    check!(tiers == [("prowl", Some(Tier::All)), ("walk", Some(Tier::Most))]);
    let some = found(&pool, &search("phrase=owl+bowling")).await;
    check!(some.tier == Some(Tier::Most));
    check!(shown(some) == ["walk", "bowling", "prowl"]);
}

#[tokio::test]
async fn the_days_asked_for_hold_a_session() {
    let pool = database(None).await;
    add_event(&pool, "tomorrow", "Tomorrow", 1, "").await;
    add_event(&pool, "far-off", "Far off", 40, "").await;

    check!(listed(&pool, &search("when=tomorrow")).await == ["tomorrow"]);
}

#[tokio::test]
async fn an_all_day_session_is_in_the_days_it_takes_up_for_everyone() {
    let pool = database(None).await;
    add_event(&pool, "sydney", "All day April 1 in Sydney", 1, "").await;
    // Midnight to 11:59 PM on April 1, 2031, in Sydney, which is still
    // March 31 in Los Angeles when it begins.
    sqlx::query(
        "UPDATE event_instances SET begin = '2031-03-31T13:00:00Z', \"end\" = '2031-04-01T12:59:00Z' \
         WHERE event_id = 'sydney'",
    )
    .execute(&pool)
    .await
    .unwrap();
    check!(crate::event::settle_session_days(&pool).await.unwrap() == 1);
    check!(crate::event::settle_session_days(&pool).await.unwrap() == 0);

    let near_los_angeles = |month: &str| search(&format!("when={month}&tz=America/Los_Angeles"));
    check!(listed(&pool, &near_los_angeles("2031-04")).await == ["sydney"]);
    check!(listed(&pool, &near_los_angeles("2031-03")).await.is_empty());
}

#[tokio::test]
async fn near_means_within_fifty_miles_or_in_the_area() {
    let pool = database(None).await;
    let (latitude, longitude) = (40.78, -73.97);
    add_event(
        &pool,
        "close",
        "Close",
        1,
        &point(latitude + 0.5, longitude),
    )
    .await;
    add_event(
        &pool,
        "too-far",
        "Too far",
        1,
        &point(latitude + 1.0, longitude),
    )
    .await;
    add_event(
        &pool,
        "covering",
        "Covering",
        2,
        &square(latitude, longitude, 2.0),
    )
    .await;
    add_event(&pool, "online", "Online", 1, "entirely_online = 1").await;

    let near = search(&format!(
        "where=place&location=Manhattan&longitude={longitude}&latitude={latitude}"
    ));
    check!(listed(&pool, &near).await == ["close", "covering"]);

    let online = search("where=online");
    check!(listed(&pool, &online).await == ["online"]);
}

/// A state holds what falls in its region, as the region cache has it, not
/// what's in its bounding box: Evansville, Indiana, is in Kentucky's.
#[tokio::test]
async fn a_state_holds_what_falls_in_it() {
    let pool = database(None).await;
    add_event(&pool, "columbus", "Columbus", 1, &point(39.96, -83.0)).await;
    add_event(&pool, "denver", "Denver", 1, &point(39.74, -104.99)).await;
    add_event(&pool, "evansville", "Evansville", 1, &point(37.97, -87.57)).await;
    falls_in(&pool, "columbus", "Ohio").await;
    falls_in(&pool, "denver", "Colorado").await;
    falls_in(&pool, "evansville", "Indiana").await;

    check!(listed(&pool, &search("where=place&location=Ohio")).await == ["columbus"]);
    check!(
        listed(&pool, &search("where=place&location=Kentucky"))
            .await
            .is_empty()
    );
    check!(listed(&pool, &search("where=place&location=Indiana")).await == ["evansville"]);
}

#[tokio::test]
async fn a_type_asked_for_is_one_the_event_picked() {
    let pool = database(None).await;
    add_event(&pool, "blitz", "Blitz", 1, "").await;
    add_event(&pool, "talk", "Talk", 1, "").await;
    sqlx::query(
        "INSERT INTO choice_assignments (target, list, value) VALUES ('blitz', ?, 'bioblitz')",
    )
    .bind(ChoiceList::EventFormat)
    .execute(&pool)
    .await
    .unwrap();

    check!(listed(&pool, &search("format=bioblitz")).await == ["blitz"]);
    check!(listed(&pool, &search("venue=bioblitz")).await.is_empty());
}

#[tokio::test]
async fn any_topic_asked_for_will_do_and_ages_asked_for_are_let_go() {
    let pool = database(None).await;
    for (slug, list, value) in [
        ("birds", ChoiceList::Topic, "birds"),
        ("ocean", ChoiceList::Topic, "ocean"),
        ("ocean", ChoiceList::Audience, "adults"),
        ("adults", ChoiceList::Audience, "adults"),
    ] {
        if value != "adults" || slug == "adults" {
            add_event(&pool, slug, slug, 1, "").await;
        }
        sqlx::query("INSERT INTO choice_assignments (target, list, value) VALUES (?, ?, ?)")
            .bind(slug)
            .bind(list)
            .bind(value)
            .execute(&pool)
            .await
            .unwrap();
    }

    let mut either = listed(&pool, &search("topic=birds&topic=ocean")).await;
    either.sort();
    check!(either == ["birds", "ocean"]);
    check!(listed(&pool, &search("topic=ocean&audience=adults")).await == ["ocean"]);
    check!(listed(&pool, &search("topic=birds&audience=adults")).await == ["birds"]);
}

/// Five events: near Raleigh or far from it, joinable online or not, and one
/// held only online, whose point is only where its organizers are.
async fn near_and_online(pool: &SqlitePool) {
    let raleigh = point(35.78, -78.64);
    let oakland = point(37.8, -122.27);
    let also_online = |place: &str| format!("{place}, also_online = 1");
    let only_online = format!("{raleigh}, entirely_online = 1");
    add_event(pool, "near", "Near", 1, &raleigh).await;
    add_event(
        pool,
        "near-online",
        "Near and online",
        2,
        &also_online(&raleigh),
    )
    .await;
    add_event(pool, "far", "Far", 3, &oakland).await;
    add_event(
        pool,
        "far-online",
        "Far and online",
        4,
        &also_online(&oakland),
    )
    .await;
    add_event(pool, "online", "Online", 5, &only_online).await;
    for (id, state) in [
        ("near", "North Carolina"),
        ("near-online", "North Carolina"),
        ("far", "California"),
        ("far-online", "California"),
    ] {
        falls_in(pool, id, state).await;
    }
}

/// Add an event that can be done anywhere, whose point is only where its
/// organizers are, and one that says nothing of where it is but that it can
/// be joined online.
async fn done_anywhere_and_unplaced(pool: &SqlitePool) {
    add_event(
        pool,
        "done-anywhere",
        "Done anywhere",
        6,
        &format!(
            "{}, location_type = '{}'",
            point(35.78, -78.64),
            crate::project::location::ANYWHERE
        ),
    )
    .await;
    add_event(
        pool,
        "unplaced",
        "Unplaced and online",
        7,
        "also_online = 1",
    )
    .await;
}

const NEAR_RALEIGH: &str = "where=place&location=Raleigh&longitude=-78.64&latitude=35.78";

#[tokio::test]
async fn every_event_is_in_one_list() {
    let pool = database(None).await;
    near_and_online(&pool).await;
    done_anywhere_and_unplaced(&pool).await;
    let expected = |lists: [&[&str]; 3]| {
        lists.map(|list| list.iter().map(|slug| slug.to_string()).collect::<Vec<_>>())
    };

    // One that's near and can be joined online is listed as near. A state's
    // events are told apart alike.
    let near = search(NEAR_RALEIGH);
    for given in [&near, &search("where=place&location=North Carolina")] {
        check!(
            listings(&pool, given).await
                == expected([
                    &["near", "near-online"],
                    &["far-online", "online", "unplaced"],
                    &["done-anywhere"],
                ])
        );
    }

    let everywhere = search("where=any");
    check!(
        listings(&pool, &everywhere).await
            == expected([
                &["near", "near-online", "far", "far-online", "unplaced"],
                &["online"],
                &["done-anywhere"],
            ])
    );

    // Nothing's held back from a search of only what's online.
    let only_online = search("where=online");
    check!(
        listed(&pool, &only_online).await == ["near-online", "far-online", "online", "unplaced"]
    );

    // The map counts what it shows, and neither what's only online nor what
    // can be done anywhere is on it.
    for (shown, count) in [(near, 2), (everywhere, 4), (only_online, 2)] {
        let map = EventSearch {
            display: Display::Map,
            ..shown
        };
        let span = map.span(Timestamp::now());
        let section = map.mapped_section();
        check!(map.count_in(&pool, section, span).await.unwrap().0 == count);
        check!(map.mapped_in(&pool, span).await.unwrap().len() == count as usize);
    }
}

#[tokio::test]
async fn an_event_done_anywhere_and_joined_online_is_virtual() {
    let pool = database(None).await;
    let anywhere = crate::project::location::ANYWHERE;
    for (slug, online) in [("only", "entirely_online"), ("also", "also_online")] {
        let set = format!("location_type = '{anywhere}', {online} = 1");
        add_event(&pool, slug, slug, 1, &set).await;
    }

    let [held, mut joined, done_anywhere] = listings(&pool, &search("where=any")).await;
    joined.sort();
    check!(held.is_empty());
    check!(joined == ["also", "only"]);
    check!(done_anywhere.is_empty());
}

async fn found(pool: &SqlitePool, search: &EventSearch) -> Found {
    Found::of(pool, search, 1, search.span(Timestamp::now()))
        .await
        .unwrap()
}

/// What's offered, as its query and how many events it finds.
fn offered(found: &Found) -> Option<(&str, u32)> {
    let offer = found.offer.as_ref()?;
    let (_, query) = offer.address.split_once('?')?;
    Some((query, offer.count))
}

#[tokio::test]
async fn each_list_starts_short_and_leads_to_the_whole_of_it() {
    let pool = database(None).await;
    for day in 1..=7 {
        let slug = format!("online-{day}");
        add_event(&pool, &slug, &slug, day, "entirely_online = 1").await;
    }
    add_event(&pool, "near", "Near", 1, &point(35.78, -78.64)).await;

    let overview = found(&pool, &search(NEAR_RALEIGH)).await;
    check!(overview.is_overview);
    check!(overview.total == 8);

    // An empty list isn't there.
    check!(overview.listings.len() == 2);
    let [held, joined] = &overview.listings[..] else {
        return;
    };
    check!((held.title, held.total, &held.more) == ("Nearby events", 1, &None));
    check!((joined.title, joined.total, joined.events.len()) == ("Virtual events", 7, 6));
    check!(joined.more == Some(format!("{PATH}?{NEAR_RALEIGH}&list=virtual")));

    let whole = found(&pool, &search(&format!("{NEAR_RALEIGH}&list=virtual"))).await;
    check!(!whole.is_overview);
    check!(whole.listings.len() == 1);
    check!(whole.listings[0].events.len() == 7);
    check!(whole.listings[0].more == None);

    let only_online = found(&pool, &search("where=online")).await;
    check!(!only_online.is_overview);
    check!(only_online.listings[0].events.len() == 7);
}

#[tokio::test]
async fn a_search_with_none_held_there_says_so_and_offers_those_elsewhere() {
    let pool = database(None).await;
    near_and_online(&pool).await;
    const NOME: &str = "where=place&location=Nome&longitude=-165.4&latitude=64.5";

    let nome = found(&pool, &search(NOME)).await;
    check!(nome.nothing_held);
    check!(nome.listings[0].section == Section::Held);
    check!(nome.listings[0].total == 0);
    check!(nome.total == 3);
    check!(offered(&nome) == Some(("where=any&list=in-person", 4)));

    let map = found(&pool, &search(&format!("{NOME}&map"))).await;
    check!(map.mapped.is_empty());
    check!(offered(&map) == Some(("where=any&map=", 4)));

    // A search of only what's online is offered them too.
    let only_online = found(&pool, &search("where=online")).await;
    check!(!only_online.nothing_held);
    check!(offered(&only_online) == Some(("where=any&list=in-person", 4)));

    for query in [NEAR_RALEIGH, "where=any", "where=any&tag=nothing"] {
        check!(
            offered(&found(&pool, &search(query)).await) == None,
            "{query}"
        );
    }
}

#[tokio::test]
async fn a_place_that_cant_be_found_shows_all_locations() {
    let pool = database(None).await;
    near_and_online(&pool).await;

    for query in ["", "where=place&location=Atlantis"] {
        let found = found(&pool, &search(query)).await;
        check!(!found.nothing_held, "{query}");
        check!(found.total == 5, "{query}");
        check!(found.listings[0].title == "In-person events", "{query}");
        check!(offered(&found) == None, "{query}");
    }
}

#[tokio::test]
async fn the_page_says_where_the_events_are_and_how_to_look_elsewhere() {
    let pool = database(None).await;
    near_and_online(&pool).await;

    let html = async |query: &str| {
        let search = search(query);
        let mut found = found(&pool, &search).await;
        let listings = std::mem::take(&mut found.listings)
            .into_iter()
            .map(|listing| listing.with_events(Vec::new()))
            .collect();
        page_content(search, lists(), found, listings, Timestamp::now())
            .unwrap()
            .render_once()
            .unwrap()
    };

    let near = html(NEAR_RALEIGH).await;
    check!(near.contains(r#"<h1 class="finder__title">Events near Raleigh</h1>"#));
    check!(near.contains("data-change-location>Change location</a>"));
    check!(near.contains(r#">Nearby events <span class="finder__list-count">(2)</span></h2>"#));
    check!(near.contains(r##"href="#finder-list-in-person" data-jump>Nearby (2)</a>"##));
    check!(near.contains(r##"href="#finder-list-virtual" data-jump>Virtual (2)</a>"##));
    check!(!near.contains("#finder-list-anywhere"));
    check!(!near.contains("See in-person events"));

    let unknown = html("").await;
    check!(unknown.contains("We couldn&rsquo;t tell where you are"));
    check!(unknown.contains("Events in all locations</h1>"));
    // Where says so too, as the results are from all locations.
    check!(unknown.contains(r#"<option value="any" selected>All locations</option>"#));
    check!(!unknown.contains(r#"<option value="near" data-default selected>"#));

    let nome = "where=place&location=Nome&longitude=-165.4&latitude=64.5";
    let nome = html(nome).await;
    check!(nome.contains("No upcoming events near Nome match your search."));
    check!(nome.contains("See in-person events in all locations (4)"));
    check!(nome.contains(">Nearby events</h2>"));
    check!(nome.contains("data-jump>Nearby (0)</a>"));

    // With nothing found at all, that's said to everyone.
    let nothing = html("where=any&tag=nothing").await;
    check!(nothing.contains("No upcoming events match your search."));
    check!(!nothing.contains("data-jump"));

    let whole = html("list=virtual").await;
    check!(whole.contains(r#"<input type="hidden" name="list" value="virtual" data-clearable>"#));
    check!(!whole.contains("finder__list-count"));
    check!(whole.contains("Back to all results"));
    check!(!near.contains("Back to all results"));
    check!(!whole.contains("data-jump"));

    // The heading says what the list is.
    let only_online = html("where=online").await;
    check!(only_online.contains(r#"<h2 class="finder__list-title sr-only""#));
    check!(!only_online.contains("data-change-location"));
    check!(!only_online.contains("Back to all results"));

    // A kind of venue asked for is still asked for, though the form doesn't
    // offer it, and isn't counted among the choices the form offers.
    let park = html("where=any&venue=park").await;
    check!(park.contains(r#"<input type="hidden" name="venue" value="park" data-clearable>"#));
    check!(park.contains("<summary>More filters</summary>"));
    check!(park.contains(">Park <span"));
    let bioblitz = html("where=any&venue=park&format=bioblitz").await;
    check!(bioblitz.contains("<summary>More filters (1)</summary>"));
    // Under the list's heading, as the event form and page name it.
    check!(bioblitz.contains("<legend>Event format</legend>"));
    // One that names no value has no box, and isn't counted.
    let unknown = html("where=any&format=nothing").await;
    check!(unknown.contains("<summary>More filters</summary>"));
    // A retired type asked for has no box either: it's kept as it is, and
    // isn't counted.
    let retired = html("where=any&format=webinar").await;
    check!(!retired.contains(r#"type="checkbox" name="format" value="webinar""#));
    check!(
        retired.contains(r#"<input type="hidden" name="format" value="webinar" data-clearable>"#)
    );
    check!(retired.contains("<summary>More filters</summary>"));
    check!(retired.contains(">Webinar <span"));

    // Everything but where and when is in the one foldout, open and
    // counted when something in it is chosen: the types, the topics, then
    // only events open to everyone.
    let everyone = html("where=any").await;
    check!(everyone.contains("<summary>More filters</summary>"));
    check!(!everyone.contains("<details class=\"finder__more\" open>"));
    check!(everyone.contains(
        r#"<input type="checkbox" name="who" value="everyone"> <span>Only events open to everyone</span>"#
    ));
    let open = html("where=any&who=everyone").await;
    check!(open.contains(r#"<input type="checkbox" name="who" value="everyone" checked>"#));
    check!(open.contains(
        r#"<details class="finder__more" open>
          <summary>More filters (1)</summary>"#
    ));

    // Specific audiences, which the form doesn't offer, are still searched
    // for, kept by the form and taken away by a chip.
    let group = html("where=any&who=group").await;
    check!(group.contains(r#"<input type="hidden" name="who" value="group" data-clearable>"#));
    check!(!group.contains(r#"name="who" value="everyone" checked"#));
    check!(group.contains("<summary>More filters</summary>"));

    // Only topics no list has are kept out of sight.
    let topical = html("where=any&topic=birds&topic=nothing").await;
    check!(topical.contains("<summary>More filters (1)</summary>"));
    check!(topical.contains("<legend>Topics</legend>"));
    check!(topical.contains(r#"<input type="checkbox" name="topic" value="birds" checked>"#));
    check!(!topical.contains(r#"type="hidden" name="topic" value="birds""#));
    check!(
        topical.contains(r#"<input type="hidden" name="topic" value="nothing" data-clearable>"#)
    );
    check!(topical.find(r#"name="format""#) < topical.find(r#"name="topic""#));
    check!(topical.find(r#"name="topic""#) < topical.find(r#"name="who""#));
    // Ages aren't offered or searched by, and an address that asks for one
    // has it let go: the form doesn't keep it.
    let aged = html("where=any&who=group&audience=ages-13-17").await;
    check!(!aged.contains("<legend>Ages</legend>"));
    check!(!aged.contains(r#"name="audience""#));
    check!(!aged.contains("Teens (13-17)"));

    // Where offers In person anywhere, and starts from Near me.
    check!(everyone.contains(r#"<option value="any" selected>All locations</option>"#));
    check!(everyone.contains(r#"<option value="near" data-default>Near me</option>"#));
    check!(everyone.contains(r#"<option value="in-person">In person anywhere</option>"#));
    check!(everyone.find(r#"value="any""#) < everyone.find(r#"value="near""#));

    // When offers the usual spans and the days chosen, and keeps a choice it
    // doesn't usually offer.
    check!(near.contains(r#"<option value="any" selected>Upcoming events</option>"#));
    check!(near.contains(r#"<option value="this-month">This month</option>"#));
    check!(near.contains(r#"<option value="dates">Custom dates…</option>"#));
    check!(!near.contains(r#"<optgroup"#));
    let tomorrow = r#"<option value="tomorrow""#;
    check!(!near.contains(tomorrow));
    let soon = html("when=tomorrow").await;
    check!(soon.contains(&format!("{tomorrow} selected")));
    let chosen = html("when=dates&from=2031-04-10&to=2031-04-03").await;
    check!(chosen.contains(r#"<option value="dates" selected>Custom dates…</option>"#));
    check!(chosen.contains(r#"<input type="date" name="from" value="2031-04-03">"#));
    check!(chosen.contains(r#"<input type="date" name="to" value="2031-04-10">"#));

    // A month is chosen however its address spells it.
    for query in ["when=2031-04", "when=in-month&month=2031-04"] {
        let april = html(query).await;
        check!(april.contains(r#"<option value="2031-04" selected>April 2031</option>"#));
    }

    let map = html("where=any&map").await;
    check!(map.contains("4 upcoming events on the map"));
    let empty = html("where=any&tag=nothing&map").await;
    check!(empty.contains("No upcoming events to show on the map."));
}

#[tokio::test]
async fn the_map_holds_only_what_is_at_a_place() {
    let pool = database(None).await;
    add_event(&pool, "placed", "Placed", 1, &point(39.96, -83.0)).await;
    add_event(&pool, "online", "Online", 1, "entirely_online = 1").await;

    let map = search("where=any&map");
    let mapped = map
        .mapped_in(&pool, map.span(Timestamp::now()))
        .await
        .unwrap();
    check!(mapped.len() == 1);
    check!(mapped[0].name == "Placed");
    check!(mapped[0].link == "/events/placed");
}

/// Back on "Near me", the form still sends the place it was at; the
/// address shown after the swap is the search's own, without it.
#[test]
fn a_searchs_address_is_what_it_searched_by() {
    let near_me = search(
        "where=near&location=Raleigh&longitude=-78.6&latitude=35.8&when=today&tz=America/New_York",
    );
    check!(
        search_address(&near_me, 2) == format!("{PATH}?when=today&tz=America%2FNew_York&page=2")
    );

    let mut headers = poem::http::HeaderMap::new();
    check!(!swapping(&headers));
    headers.insert("HX-Request", "true".parse().unwrap());
    check!(swapping(&headers));
    headers.insert("HX-History-Restore-Request", "true".parse().unwrap());
    check!(!swapping(&headers));
}

#[test]
fn who_can_participate_is_everyone_unless_asked() {
    check!(search("").who == Who::All);
    check!(search("who=nonsense").who == Who::All);
    check!(search_address(&search("who="), 1) == PATH);

    let open = search("who=everyone");
    check!(open.who == Who::Everyone);
    check!(search_address(&open, 1) == format!("{PATH}?who=everyone"));
    let chips = chips(&open, &lists());
    check!(chips.len() == 1);
    check!(chips[0].label == "Open to everyone");
    check!(chips[0].address == PATH);
    check!(super::chips(&search("who=group"), &lists())[0].label == "For specific audiences");
}

#[tokio::test]
async fn an_event_for_specific_audiences_is_one_that_says_it_is() {
    let pool = database(None).await;
    add_event(&pool, "open", "Open", 1, "").await;
    // More about who an event open to everyone is for doesn't limit it.
    add_event(
        &pool,
        "details",
        "Details",
        2,
        "limited_to = 'Children must come with an adult.'",
    )
    .await;
    add_event(&pool, "scouts", "Scouts", 3, "specific_audience = 1").await;

    check!(listed(&pool, &search("where=any")).await == ["open", "details", "scouts"]);
    check!(listed(&pool, &search("where=any&who=everyone")).await == ["open", "details"]);
    check!(listed(&pool, &search("where=any&who=group")).await == ["scouts"]);
}

/// What's judged off topic is left out of every list, and of the count.
#[tokio::test]
async fn what_is_judged_off_topic_is_left_out() {
    let pool = database(None).await;
    add_event(&pool, "prowl", "Owl Prowl", 5, "").await;
    add_event(
        &pool,
        "walk",
        "Creek Walk",
        1,
        "description = 'Owls may call.'",
    )
    .await;

    let judged = EventSearch {
        off_topic: vec!["walk".into()],
        ..search("phrase=owls")
    };
    let found = found(&pool, &judged).await;
    check!(found.total == 1);
    let shown: Vec<String> = found
        .listings
        .into_iter()
        .flat_map(|listing| listing.events)
        .map(|hit| hit.slug)
        .collect();
    check!(shown == ["prowl"]);
}
