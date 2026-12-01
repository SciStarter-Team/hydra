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
            list: ChoiceList::EventVenue,
            slug: "park".into(),
            name: "Park".into(),
            position: 1,
            orrery_id: Some(9),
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
}

#[test]
fn a_search_reads_back_from_its_parameters() {
    let given = search(
        "where=place&location=Raleigh&longitude=-78.6&latitude=35.8&from=2026-12-01\
         &until=2026-12-07&tz=America/New_York&format=bioblitz&venue=park&tag=csm&map=",
    );
    check!(given.whereabouts == Whereabouts::AtPlace);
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
fn days_are_the_visitors() {
    let given = search("from=2026-12-01&until=2026-12-01&tz=America/New_York");
    let now: Timestamp = "2026-11-30T12:00:00Z".parse().unwrap();
    check!(given.start(now) == "2026-12-01T05:00:00Z".parse::<Timestamp>().unwrap());
    check!(given.end() == Some("2026-12-02T05:00:00Z".parse().unwrap()));

    let unknown = search("tz=Nowhere/Special");
    check!(unknown.zone == DEFAULT_ZONE);
    check!(unknown.start(now) == now);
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
fn a_chip_names_the_days_and_takes_them_away() {
    let given = search("from=2026-12-01&until=2026-12-07&format=bioblitz");
    let chips = chips(&given, &lists());
    let labels: Vec<&str> = chips.iter().map(|chip| chip.label.as_str()).collect();
    check!(labels == ["Dec 1, 2026 – Dec 7, 2026", "Bioblitz"]);
    check!(chips[0].address == "/events?format=bioblitz");
}

/// The slugs of the events a search lists from now, in its order.
async fn listed(pool: &SqlitePool, search: &EventSearch) -> Vec<String> {
    search
        .page_in(pool, 1, Timestamp::now())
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
    add_event(&pool, "soon", "Soon", 2, "").await;
    add_event(&pool, "far-off", "Far off", 40, "").await;

    let today = Timestamp::now().to_zoned(TimeZone::UTC).date();
    let until = today.checked_add(10.days()).unwrap();
    let within = search(&format!("from={today}&until={until}"));
    check!(listed(&pool, &within).await == ["soon"]);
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
async fn the_map_holds_only_what_is_at_a_place() {
    let pool = database(None).await;
    add_event(&pool, "placed", "Placed", 1, &point(39.96, -83.0)).await;
    add_event(&pool, "online", "Online", 1, "entirely_online = 1").await;

    let mapped = search("map")
        .mapped_in(&pool, Timestamp::now())
        .await
        .unwrap();
    check!(mapped.len() == 1);
    check!(mapped[0].name == "Placed");
    check!(mapped[0].link == "/events/placed");
}
