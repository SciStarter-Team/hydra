use assert2::check;
use sqlx::SqlitePool;

use super::*;
use crate::{
    search::fixtures::{add_event, point, square},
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
        },
        ChoiceValue {
            list: ChoiceList::EventFormat,
            slug: "online".into(),
            name: "Online".into(),
            position: 2,
            orrery_id: Some(405),
            deprecated: None,
        },
        ChoiceValue {
            list: ChoiceList::EventVenue,
            slug: "park".into(),
            name: "Park".into(),
            position: 1,
            orrery_id: Some(9),
            deprecated: None,
        },
        ChoiceValue {
            list: ChoiceList::Topic,
            slug: "birds".into(),
            name: "Birds".into(),
            position: 1,
            orrery_id: Some(3),
            deprecated: None,
        },
    ])
}

fn search(query: &str) -> EventSearch {
    EventSearch::of(&FinderParams::parse(query), &lists())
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
fn online_events_and_ones_done_anywhere_are_wanted_as_well() {
    // The form's checkbox, and the Vue finder's addresses.
    for (query, whereabouts, with_online) in [
        ("where=near&online=1", Whereabouts::NearMe, true),
        ("where=any&online=1", Whereabouts::AllLocations, true),
        ("where=any", Whereabouts::AllLocations, false),
        ("where=online&online=1", Whereabouts::Online, false),
        ("online=true", Whereabouts::Online, false),
        ("online", Whereabouts::Online, false),
    ] {
        let given = search(query);
        check!(given.whereabouts == whereabouts, "{query}");
        check!(given.with_online == with_online, "{query}");
    }

    // What can be done anywhere is in all locations already.
    check!(search("where=near&anywhere=1").with_anywhere);
    check!(search("anywhere").with_anywhere);
    check!(!search("where=any&anywhere=1").with_anywhere);
    check!(!search("where=online&anywhere=1").with_anywhere);

    for query in [
        "where=near&online=1",
        "where=near&anywhere=1",
        "where=near&online=1&anywhere=1",
        "where=any&online=1",
        "where=online",
    ] {
        check!(search_address(&search(query), 1) == format!("{PATH}?{query}"));
    }
}

#[test]
fn a_search_can_be_widened_step_by_step() {
    let wider = |query: &str| -> Vec<(&str, String)> {
        search(query)
            .wider()
            .into_iter()
            .map(|(label, search)| (label, search_address(&search, 1)))
            .collect()
    };
    let expected = |offers: &[(&'static str, &str)]| -> Vec<(&str, String)> {
        offers
            .iter()
            .map(|(label, query)| (*label, format!("{PATH}?{query}")))
            .collect()
    };
    check!(
        wider("format=bioblitz")
            == expected(&[
                ("Virtual events", "where=near&online=1&format=bioblitz"),
                (
                    "Events you can do anywhere",
                    "where=near&anywhere=1&format=bioblitz"
                ),
            ])
    );
    check!(
        wider("where=near&online=1")
            == expected(&[(
                "Events you can do anywhere",
                "where=near&online=1&anywhere=1"
            )])
    );
    check!(wider("where=any") == expected(&[("Virtual events", "where=any&online=1")]));
    check!(
        wider("where=online") == expected(&[("Events that aren’t virtual", "where=any&online=1")])
    );
    check!(wider("where=any&online=1").is_empty());
    check!(wider("where=near&online=1&anywhere=1").is_empty());
}

#[test]
fn a_filter_taken_away_goes_back_to_what_the_page_opens_with() {
    let chips: Vec<(String, String)> = chips(
        &search("where=place&location=Ohio&online=1&anywhere=1"),
        &lists(),
    )
    .into_iter()
    .map(|chip| (chip.label, chip.address))
    .collect();
    check!(
        chips
            == [
                (
                    "In Ohio".to_owned(),
                    format!("{PATH}?where=near&online=1&anywhere=1")
                ),
                (
                    "Virtual events too".to_owned(),
                    format!("{PATH}?where=place&location=Ohio&anywhere=1")
                ),
                (
                    "Events you can do anywhere too".to_owned(),
                    format!("{PATH}?where=place&location=Ohio&online=1")
                ),
            ]
    );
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
        "where=place&location=Raleigh&longitude=-78.6&latitude=35.8&online=1&anywhere=1&when=in-month\
         &month=2027-04&tz=America/New_York&format=bioblitz&venue=park&tag=csm&map=",
    );
    check!(given.whereabouts == Whereabouts::AtPlace);
    check!(given.with_online);
    check!(given.with_anywhere);
    check!(given.display == Display::Map);
    check!(given.types.len() == 2);

    let address = search_address(&given, 1);
    let (_, query) = address.split_once('?').unwrap();
    check!(search(query) == given);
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
fn topics_and_ages_are_searched_by_slug_name_or_orrery_id() {
    for topic in ["birds", "Birds", "3"] {
        check!(search(&format!("topic={topic}")).topics == ["birds"]);
    }

    let given = search("topic=3&audience=adults");
    check!(search_address(&given, 1) == "/events?topic=birds&audience=adults");

    // A chip takes away its own; one that names nothing has none.
    let chips = chips(&given, &lists());
    check!(chips.len() == 1);
    check!(chips[0].label == "Birds");
    check!(chips[0].address == "/events?audience=adults");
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
                until: Some(at("2026-12-02T05:00:00Z"))
            }
    );
    check!(
        search("when=tomorrow&tz=America/New_York").span(now)
            == Span {
                from: at("2026-12-02T05:00:00Z"),
                until: Some(at("2026-12-03T05:00:00Z"))
            }
    );

    let unknown = search("tz=Nowhere/Special");
    check!(unknown.zone == DEFAULT_ZONE);
    check!(
        unknown.span(now)
            == Span {
                from: now,
                until: None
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

    let given = search("when=in-month&month=2027-04&tz=America/New_York&format=bioblitz");
    let chips = chips(&given, &lists());
    let labels: Vec<&str> = chips.iter().map(|chip| chip.label.as_str()).collect();
    check!(labels == ["April 2027", "Bioblitz"]);
    check!(chips[0].address == "/events?format=bioblitz");

    // The type saying an event is online is offered only to a search that
    // asked for it, and is read as its place is.
    let offered = |search: &EventSearch| -> Vec<String> {
        type_groups(&lists(), search)
            .into_iter()
            .flat_map(|group| group.offered)
            .map(|(_, name)| name)
            .collect()
    };
    check!(offered(&search("")) == ["Bioblitz", "Park"]);
    let online = search("format=online");
    check!(offered(&online) == ["Bioblitz", "Virtual", "Park"]);
    let chips = super::chips(&online, &lists());
    check!(chips[0].label == "Virtual");
}

/// The slugs of the events a search lists from now, in its order.
async fn listed(pool: &SqlitePool, search: &EventSearch) -> Vec<String> {
    search
        .page_in(pool, 1, search.span(Timestamp::now()))
        .await
        .unwrap()
        .0
        .into_iter()
        .map(|hit| hit.slug)
        .collect()
}

#[tokio::test]
async fn the_soonest_come_first_and_the_past_not_at_all() {
    let pool = database(None).await;
    add_event(&pool, "later", "Later", 5, "").await;
    add_event(&pool, "sooner", "Sooner", 1, "").await;
    add_event(&pool, "over", "Over", -3, "").await;

    check!(listed(&pool, &search("")).await == ["sooner", "later"]);
}

#[tokio::test]
async fn the_days_asked_for_hold_a_session() {
    let pool = database(None).await;
    add_event(&pool, "tomorrow", "Tomorrow", 1, "").await;
    add_event(&pool, "far-off", "Far off", 40, "").await;

    check!(listed(&pool, &search("when=tomorrow")).await == ["tomorrow"]);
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

#[tokio::test]
async fn a_state_holds_what_is_in_its_box() {
    let pool = database(None).await;
    add_event(&pool, "columbus", "Columbus", 1, &point(39.96, -83.0)).await;
    add_event(&pool, "denver", "Denver", 1, &point(39.74, -104.99)).await;

    check!(listed(&pool, &search("where=place&location=Ohio")).await == ["columbus"]);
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
async fn any_topic_asked_for_will_do_but_the_ages_must_match_too() {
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
    check!(
        listed(&pool, &search("topic=birds&audience=adults"))
            .await
            .is_empty()
    );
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
}

/// Add an event that can be done anywhere, whose point is only where its
/// organizers are.
async fn done_anywhere_near_raleigh(pool: &SqlitePool) {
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
}

const NEAR_RALEIGH: &str = "where=place&location=Raleigh&longitude=-78.64&latitude=35.78";

#[tokio::test]
async fn online_events_and_ones_done_anywhere_are_added_to_those_near() {
    let pool = database(None).await;
    near_and_online(&pool).await;

    let near = search(NEAR_RALEIGH);
    check!(listed(&pool, &near).await == ["near", "near-online"]);

    let and_online = search(&format!("{NEAR_RALEIGH}&online=1"));
    check!(listed(&pool, &and_online).await == ["near", "near-online", "far-online", "online"]);

    // It isn't near its organizers: it's done wherever people are.
    done_anywhere_near_raleigh(&pool).await;
    check!(listed(&pool, &near).await == ["near", "near-online"]);
    check!(listed(&pool, &and_online).await == ["near", "near-online", "far-online", "online"]);

    let and_anywhere = search(&format!("{NEAR_RALEIGH}&anywhere=1"));
    check!(listed(&pool, &and_anywhere).await == ["near", "near-online", "done-anywhere"]);

    let and_both = search(&format!("{NEAR_RALEIGH}&online=1&anywhere=1"));
    check!(
        listed(&pool, &and_both).await
            == [
                "near",
                "near-online",
                "far-online",
                "online",
                "done-anywhere"
            ]
    );

    let all_locations = search("where=any");
    check!(
        listed(&pool, &all_locations).await
            == ["near", "near-online", "far", "far-online", "done-anywhere"]
    );

    let everything = search("where=any&online=1");
    check!(listed(&pool, &everything).await.len() == 6);

    let only_online = search("where=online");
    check!(listed(&pool, &only_online).await == ["near-online", "far-online", "online"]);

    // A state's events are narrowed and added to alike.
    let state = search("where=place&location=North Carolina");
    check!(listed(&pool, &state).await == ["near", "near-online"]);
    let state_and_online = search("where=place&location=North Carolina&online=1");
    check!(listed(&pool, &state_and_online).await.len() == 4);
    let state_and_anywhere = search("where=place&location=North Carolina&anywhere=1");
    check!(listed(&pool, &state_and_anywhere).await == ["near", "near-online", "done-anywhere"]);

    // The map counts what it shows, and neither what's only online nor what
    // can be done anywhere is on it.
    for (shown, count) in [
        (near, 2),
        (and_anywhere, 2),
        (and_online, 3),
        (everything, 4),
    ] {
        let map = EventSearch {
            display: Display::Map,
            ..shown
        };
        let span = map.span(Timestamp::now());
        check!(map.count_in(&pool, span).await.unwrap() == count);
        check!(map.mapped_in(&pool, span).await.unwrap().len() == count as usize);
    }
}

async fn found(pool: &SqlitePool, search: &EventSearch) -> Found {
    Found::of(pool, search, 1, search.span(Timestamp::now()))
        .await
        .unwrap()
}

fn offered(found: &Found) -> Vec<(&'static str, u32)> {
    found
        .offers
        .iter()
        .map(|offer| (offer.label, offer.count))
        .collect()
}

#[tokio::test]
async fn what_else_there_is_is_offered_with_how_many_it_adds() {
    let pool = database(None).await;
    near_and_online(&pool).await;
    done_anywhere_near_raleigh(&pool).await;

    let near = found(&pool, &search(NEAR_RALEIGH)).await;
    check!(!near.nothing_near);
    check!(near.total == 2);
    check!(offered(&near) == [("Virtual events", 2), ("Events you can do anywhere", 1)]);

    let online = found(&pool, &search("where=online")).await;
    check!(offered(&online) == [("Events that aren’t virtual", 3)]);

    let everything = found(&pool, &search("where=any&online=1")).await;
    check!(offered(&everything).is_empty());
}

#[tokio::test]
async fn a_search_that_finds_nothing_near_shows_everything() {
    let pool = database(None).await;
    near_and_online(&pool).await;

    // Nobody knows where the visitor is, where Atlantis is, or of an event
    // in Nome; each search keeps its address.
    for query in [
        "",
        "where=place&location=Atlantis",
        "where=place&location=Nome&longitude=-165.4&latitude=64.5",
    ] {
        let asked = search(query);
        let found = found(&pool, &asked).await;
        check!(found.nothing_near, "{query}");
        check!(found.total == 5, "{query}");
        check!(offered(&found) == [("Only virtual events", 3)], "{query}");
    }

    let elsewhere = found(&pool, &search("where=any&tag=nothing")).await;
    check!(!elsewhere.nothing_near);
    check!(elsewhere.total == 0);
    check!(elsewhere.offers.is_empty());
}

#[tokio::test]
async fn the_page_says_where_the_events_are_and_how_to_look_elsewhere() {
    let pool = database(None).await;
    near_and_online(&pool).await;

    let html = async |query: &str| {
        let search = search(query);
        let found = found(&pool, &search).await;
        page_content(search, &lists(), found, Vec::new(), Timestamp::now())
            .unwrap()
            .render_once()
            .unwrap()
    };

    let near = html(NEAR_RALEIGH).await;
    check!(near.contains("Events <strong>near Raleigh</strong>."));
    check!(near.contains("data-change-location>Change location</a>"));
    check!(near.contains("Virtual events (2)"));
    check!(near.contains(r#"name="online" value="1">"#));

    let unknown = html("").await;
    check!(unknown.contains("We couldn&rsquo;t tell where you are"));
    check!(unknown.contains("Show instead:"));

    let nome = html("where=place&location=Nome&longitude=-165.4&latitude=64.5&online=").await;
    check!(nome.contains("Events <strong>near Nome</strong>, and virtual events."));

    check!(near.contains(r#"name="anywhere" value="1">"#));
    let anywhere = html(&format!("{NEAR_RALEIGH}&anywhere=1")).await;
    check!(anywhere.contains("near Raleigh</strong>, and events you can do anywhere."));
    let both = html(&format!("{NEAR_RALEIGH}&online=1&anywhere=1")).await;
    check!(both.contains("near Raleigh</strong>, virtual events, and events you can do anywhere."));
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
