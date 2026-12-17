use assert2::check;
use sqlx::SqlitePool;

use super::*;
use crate::{
    search::fixtures::{add_event, add_project, point, square},
    test_db::database,
};

#[test]
fn a_zero_or_unreadable_coordinate_is_no_coordinate() {
    check!(coordinate(Some("-78.64")) == Some(-78.64));
    check!(coordinate(Some(" 40.5 ")) == Some(40.5));
    check!(coordinate(Some("0")) == None);
    check!(coordinate(Some("north")) == None);
    check!(coordinate(Some("NaN")) == None);
    check!(coordinate(Some("")) == None);
    check!(coordinate(None) == None);
}

#[test]
fn every_filter_is_read_back_from_its_number() {
    for code in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 99] {
        check!(Filter::from_code(code).map(Filter::code) == Some(code));
    }
    check!(Filter::from_code(15) == None);
}

#[test]
fn every_sort_is_read_back_from_the_name_it_gives_itself() {
    for sort in Sort::ALL {
        check!(Sort::from_param(sort.param()) == sort);
    }
}

#[test]
fn an_unknown_sort_means_most_recently_updated() {
    check!(Sort::from_param("-likes") == Sort::UpdatedDescending);
    check!(Sort::from_param("") == Sort::UpdatedDescending);
}

#[test]
fn the_search_the_page_opens_with_needs_no_parameters() {
    check!(FinderQuery::default().params().is_empty());
}

#[test]
fn a_search_names_what_differs_from_the_opening_one() {
    let query = FinderQuery {
        phrase: "birds".into(),
        location: "Raleigh, NC".into(),
        longitude: Some(-78.64),
        latitude: Some(35.78),
        topic: vec!["ecology".into(), "ocean".into()],
        filters: vec![Filter::Affiliate],
        sort: Sort::Created,
        sdg: "SDG_13".into(),
        events: false,
        active: false,
        ..FinderQuery::default()
    };

    check!(
        query.params()
            == vec![
                ("phrase", "birds".to_owned()),
                ("location", "Raleigh, NC".to_owned()),
                ("SDG", "SDG_13".to_owned()),
                ("longitude", "-78.64".to_owned()),
                ("latitude", "35.78".to_owned()),
                ("topic", "ecology".to_owned()),
                ("topic", "ocean".to_owned()),
                ("filters", "4".to_owned()),
                ("events", "false".to_owned()),
                ("active", "false".to_owned()),
                ("ordering", "created".to_owned()),
            ]
    );
}

#[test]
fn distance_outranks_whatever_order_was_asked_for() {
    let query = FinderQuery {
        longitude: Some(-78.64),
        latitude: Some(35.78),
        sort: Sort::Created,
        ..FinderQuery::default()
    };

    check!(query.ranks() == vec![Rank::Distance, Rank::Requested(Sort::Created)]);
}

#[test]
fn ranking_runs_popularity_location_phrase_then_the_requested_sort() {
    let query = FinderQuery {
        phrase: "bird".into(),
        location: "New Jersey".into(),
        filters: vec![Filter::Affiliate],
        ..FinderQuery::default()
    };

    check!(
        query.ranks()
            == vec![
                Rank::Popularity,
                Rank::Area,
                Rank::Phrase,
                Rank::Requested(Sort::UpdatedDescending),
            ]
    );
}

#[test]
fn best_match_ranks_the_name_that_is_the_phrase_then_the_most_joined() {
    let bird = FinderQuery {
        phrase: "bird".into(),
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    check!(bird.usual_sort() == Sort::Phrase);
    check!(bird.ranks() == vec![Rank::ExactName, Rank::Phrase, Rank::Requested(Sort::Phrase)]);
    check!(bird.params() == vec![("phrase", "bird".to_owned())]);

    // Newest first, asked for, says so.
    let newest = FinderQuery {
        sort: Sort::UpdatedDescending,
        ..bird.clone()
    };
    check!(
        newest.params()
            == vec![
                ("phrase", "bird".to_owned()),
                ("ordering", "-updated".to_owned())
            ]
    );

    // With no phrase to match, best match is newest first.
    let nothing = FinderQuery {
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    check!(nothing.usual_sort() == Sort::UpdatedDescending);
    check!(nothing.sort_meant() == Sort::UpdatedDescending);
    check!(nothing.ranks() == vec![Rank::Requested(Sort::UpdatedDescending)]);
    check!(nothing.params().is_empty());
}

#[test]
fn a_state_wins_over_a_point() {
    let query = FinderQuery {
        location: "New Jersey, USA".into(),
        longitude: Some(-78.64),
        latitude: Some(35.78),
        ..FinderQuery::default()
    };

    let Some(Place::State(state)) = query.place() else {
        panic!("{:?} is no state", query.place());
    };
    check!(state.code == "NJ");
}

#[test]
fn a_search_of_events_alone_is_not_centred_anywhere() {
    let query = FinderQuery {
        phrase: "bird".into(),
        location: "New Jersey".into(),
        longitude: Some(-78.64),
        latitude: Some(35.78),
        filters: vec![Filter::Affiliate],
        projects: false,
        ..FinderQuery::default()
    };

    check!(query.place() == None);
    check!(query.ranks() == vec![Rank::Requested(Sort::UpdatedDescending)]);
}

#[test]
fn a_phrase_matches_whole_words_with_either_number_of_its_last() {
    check!(fts_phrase("bird", PhraseMatch::WholeWord) == r#"("bird" OR "birds")"#);
    check!(fts_phrase("birds", PhraseMatch::WholeWord) == r#"("bird" OR "birds")"#);
    check!(
        fts_phrase("rain gauges", PhraseMatch::WholeWord) == r#"("rain gauge" OR "rain gauges")"#
    );
}

#[test]
fn a_prefix_matches_the_start_of_a_word() {
    check!(fts_phrase("pollin", PhraseMatch::Prefix) == r#""pollin"*"#);
    check!(fts_phrase("birds", PhraseMatch::Prefix) == r#""bird"*"#);
}

#[test]
fn fts_operators_in_a_phrase_are_taken_literally() {
    check!(fts_phrase(r#"say "hi" OR"#, PhraseMatch::Prefix) == r#""say ""hi"" OR"*"#);
    check!(fts_phrase("s", PhraseMatch::Prefix) == r#""s"*"#);
}

#[test]
fn keywords_must_all_appear() {
    let query = FinderQuery {
        phrase: " bird  migration ".into(),
        phrase_style: PhraseStyle::AllWords,
        ..FinderQuery::default()
    };

    check!(query.fts_term(PhraseMatch::Prefix) == r#""bird"* AND "migration"*"#);
}

#[test]
fn a_phrase_with_synonyms_matches_any_of_them() {
    let query = FinderQuery {
        phrase: "Osher".into(),
        ..FinderQuery::default()
    };
    check!(
        query.fts_term(PhraseMatch::WholeWord)
            == r#"(("osher" OR "oshers") OR ("olli" OR "ollis") OR ("lifelong learning" OR "lifelong learnings"))"#
    );
    check!(
        query.fts_term(PhraseMatch::Prefix) == r#"("osher"* OR "olli"* OR "lifelong learning"*)"#
    );

    let owls = FinderQuery {
        phrase: "owls".into(),
        ..FinderQuery::default()
    };
    check!(owls.fts_term(PhraseMatch::Prefix) == r#""owl"*"#);
}

/// Where the searcher stands, in Manhattan.
const NYC: (f64, f64) = (40.78, -73.97);

/// The slugs a search finds, in its order.
async fn found(pool: &SqlitePool, query: &FinderQuery) -> Vec<String> {
    query
        .page_in(pool, 1, 100)
        .await
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| hit.slug)
        .collect()
}

fn from_nyc() -> FinderQuery {
    FinderQuery {
        latitude: Some(NYC.0),
        longitude: Some(NYC.1),
        ..FinderQuery::default()
    }
}

#[tokio::test]
async fn an_area_covering_the_searcher_beats_online_however_big() {
    let pool = database(None).await;
    let (latitude, longitude) = NYC;

    add_project(
        &pool,
        "statewide",
        "Statewide",
        &square(latitude, longitude, 3.0),
    )
    .await;
    add_project(&pool, "county", "County", &square(latitude, longitude, 0.1)).await;
    add_project(&pool, "online", "Online", "entirely_online = 1").await;
    add_project(
        &pool,
        "global",
        "Global",
        &format!("location_type = '{ANYWHERE}'"),
    )
    .await;
    add_project(&pool, "nearby", "Nearby", &point(latitude + 0.5, longitude)).await;
    add_project(&pool, "far", "Far", &point(34.05, -118.24)).await;
    add_project(&pool, "nowhere", "Nowhere", "").await;

    check!(
        found(&pool, &from_nyc()).await
            == ["county", "nearby", "statewide", "global", "online", "far"]
    );
}

/// Crosses the antimeridian the way stored regions do: one part either side
/// of it, each ten degrees wide.
const SPLIT: &str = "MULTIPOLYGON(((170 -40, 180 -40, 180 -30, 170 -30, 170 -40)), \
                     ((-180 -40, -170 -40, -170 -30, -180 -30, -180 -40)))";

/// The same box drawn as one ring the long way round.
const LONG_WAY: &str = "MULTIPOLYGON(((-170 -40, 170 -40, 170 -30, -170 -30, -170 -40)))";

/// The same box drawn as one ring past 180 degrees.
const UNWRAPPED: &str = "MULTIPOLYGON(((170 -40, 190 -40, 190 -30, 170 -30, 170 -40)))";

fn region(text: &str) -> String {
    format!("regions = MultiPolygonFromText('{text}', 4326)")
}

#[tokio::test]
async fn footprints_that_cannot_be_measured_rank_by_their_point_or_last() {
    let pool = database(None).await;

    add_project(&pool, "split", "Split", &region(SPLIT)).await;
    add_project(&pool, "long-way", "Long way", &region(LONG_WAY)).await;
    add_project(
        &pool,
        "unwrapped",
        "Unwrapped",
        &format!("{}, {}", region(UNWRAPPED), point(-34.0, -175.0)),
    )
    .await;
    add_project(&pool, "online", "Online", "entirely_online = 1").await;

    // Inside the eastern part of the split region; the unwrapped one's
    // point is 111 km due north.
    let query = FinderQuery {
        latitude: Some(-35.0),
        longitude: Some(-175.0),
        ..FinderQuery::default()
    };

    check!(found(&pool, &query).await == ["unwrapped", "split", "online", "long-way"]);
}

#[tokio::test]
async fn events_rank_by_distance_and_by_how_soon_they_are() {
    let pool = database(None).await;
    let los_angeles = point(34.05, -118.24);

    add_event(
        &pool,
        "online-soon",
        "Online soon",
        1,
        "entirely_online = 1",
    )
    .await;
    add_event(
        &pool,
        "online-later",
        "Online later",
        30,
        "entirely_online = 1",
    )
    .await;
    add_event(
        &pool,
        "hybrid-far",
        "Hybrid far",
        2,
        &format!("{los_angeles}, also_online = 1"),
    )
    .await;
    add_event(
        &pool,
        "anywhere-far",
        "Anywhere far",
        3,
        &format!("{los_angeles}, location_type = '{ANYWHERE}'"),
    )
    .await;
    add_event(&pool, "far", "Far", 1, &los_angeles).await;
    add_event(&pool, "over", "Over", -1, "entirely_online = 1").await;

    check!(
        found(&pool, &from_nyc()).await
            == [
                "online-soon",
                "hybrid-far",
                "anywhere-far",
                "online-later",
                "far"
            ]
    );
}

#[tokio::test]
async fn a_state_lists_what_is_in_it_the_most_local_first() {
    let pool = database(None).await;

    add_project(&pool, "trenton", "Trenton", &point(40.22, -74.76)).await;
    add_project(
        &pool,
        "jersey-shore",
        "Jersey Shore",
        &square(39.8, -74.2, 0.5),
    )
    .await;
    add_project(&pool, "online", "Online", "entirely_online = 1").await;
    add_project(&pool, "fresno", "Fresno", &point(36.74, -119.79)).await;
    add_event(
        &pool,
        "hybrid",
        "Hybrid",
        2,
        &format!("{}, also_online = 1", point(36.74, -119.79)),
    )
    .await;

    let query = FinderQuery {
        location: "New Jersey".into(),
        ..FinderQuery::default()
    };

    check!(found(&pool, &query).await == ["trenton", "jersey-shore", "hybrid", "online"]);
}

#[tokio::test]
async fn whole_words_match_first_and_prefixes_only_when_nothing_does() {
    let pool = database(None).await;

    add_project(&pool, "ants", "Ant colonies", "").await;
    add_project(&pool, "antarctica", "Antarctica watch", "").await;
    add_project(
        &pool,
        "bees",
        "Backyard survey",
        "description = 'Count the pollinators'",
    )
    .await;

    let ant = FinderQuery {
        phrase: "ants".into(),
        ..FinderQuery::default()
    };
    check!(found(&pool, &ant).await == ["ants"]);

    let pollin = FinderQuery {
        phrase: "pollin".into(),
        ..FinderQuery::default()
    };
    check!(found(&pool, &pollin).await == ["bees"]);
}

#[tokio::test]
async fn names_holding_the_phrase_come_first() {
    let pool = database(None).await;

    add_project(
        &pool,
        "a-mention",
        "Garden survey",
        "description = 'birds and bees'",
    )
    .await;
    add_project(&pool, "b-named", "Birdwatch", "").await;
    add_project(&pool, "c-named", "Bird count", "").await;

    let query = FinderQuery {
        phrase: "bird".into(),
        sort: Sort::Created,
        ..FinderQuery::default()
    };
    check!(found(&pool, &query).await == ["c-named", "a-mention"]);

    // "Birdwatch" is only a prefix match, found when nothing matches whole.
    let query = FinderQuery {
        phrase: "birdw".into(),
        ..FinderQuery::default()
    };
    check!(found(&pool, &query).await == ["b-named"]);
}

/// Best match: the name that is the phrase, whatever its case and spacing;
/// then the other names it's in; then what more people have joined; then
/// the most recently changed.
#[tokio::test]
async fn best_match_puts_the_name_itself_first_then_the_most_joined() {
    let pool = database(None).await;

    add_project(
        &pool,
        "a-mention",
        "Garden survey",
        "description = 'bird walks'",
    )
    .await;
    add_project(
        &pool,
        "b-count",
        "Backyard Bird Count",
        "created = '2020-01-01T00:00:00Z'",
    )
    .await;
    add_project(
        &pool,
        "c-walk",
        "Bird walk",
        "created = '2025-01-01T00:00:00Z'",
    )
    .await;
    add_project(
        &pool,
        "d-joined",
        "Bird Blitz",
        "created = '2019-01-01T00:00:00Z'",
    )
    .await;
    add_project(
        &pool,
        "e-itself",
        " BIRD ",
        "created = '2018-01-01T00:00:00Z'",
    )
    .await;
    sqlx::query(
        "INSERT INTO lazy_cache (cache_key, value, updated_at) \
         VALUES ('join_counts', '{\"d-joined\": 40, \"b-count\": 7, \"a-mention\": 99}', \
                 '2026-01-01T00:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let best = FinderQuery {
        phrase: "  bird ".into(),
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    check!(found(&pool, &best).await == ["e-itself", "d-joined", "b-count", "c-walk", "a-mention"]);

    // Without the counts, what they'd rank ties, and the newest comes first.
    sqlx::query("DELETE FROM lazy_cache")
        .execute(&pool)
        .await
        .unwrap();
    check!(found(&pool, &best).await == ["e-itself", "c-walk", "b-count", "d-joined", "a-mention"]);

    // Newest first ranks the names holding the phrase first, but not the
    // name itself.
    let newest = FinderQuery {
        sort: Sort::UpdatedDescending,
        ..best
    };
    check!(
        found(&pool, &newest).await == ["c-walk", "b-count", "d-joined", "e-itself", "a-mention"]
    );
}

/// As orrery's: a project is found by where it came from; an event isn't
/// found by where it's held, which "Where" narrows by instead.
#[tokio::test]
async fn origins_are_searched_and_event_places_are_not() {
    let pool = database(None).await;

    add_project(&pool, "survey", "Garden survey", "origin = 'Anecdata.org'").await;
    add_event(
        &pool,
        "walk",
        "Morning walk",
        3,
        "location_name = 'Anecdata Park'",
    )
    .await;

    let query = FinderQuery {
        phrase: "anecdata".into(),
        ..FinderQuery::default()
    };
    check!(found(&pool, &query).await == ["survey"]);
}

#[tokio::test]
async fn inactive_projects_are_listed_only_when_asked_for_and_hidden_ones_never() {
    let pool = database(None).await;

    add_project(&pool, "active", "Active", "").await;
    add_project(&pool, "complete", "Complete", "status = 'Complete'").await;
    add_project(&pool, "ended", "Ended", "\"end\" = '2000-01-01'").await;
    add_project(&pool, "hidden", "Hidden", "status = 'Hidden'").await;
    add_project(&pool, "flagged", "Flagged", "flagged = 1").await;

    let sorted = |mut slugs: Vec<String>| {
        slugs.sort();
        slugs
    };

    check!(sorted(found(&pool, &FinderQuery::default()).await) == ["active"]);

    let inactive = FinderQuery {
        active: false,
        ..FinderQuery::default()
    };
    check!(sorted(found(&pool, &inactive).await) == ["active", "complete", "ended"]);

    let any_status = FinderQuery {
        filters: vec![Filter::AllStatuses],
        ..FinderQuery::default()
    };
    check!(sorted(found(&pool, &any_status).await) == ["active", "complete", "ended"]);
}

#[tokio::test]
async fn tags_goals_choices_and_filters_narrow_the_search() {
    let pool = database(None).await;

    add_project(
        &pool,
        "tagged",
        "Tagged",
        "sustainable_development_goals = 'SDG_15,SDG_2'",
    )
    .await;
    add_project(&pool, "plain", "Plain", "").await;
    add_project(&pool, "in-usa", "In the USA", "").await;
    add_project(&pool, "abroad", "Abroad", &point(48.85, 2.35)).await;
    add_project(
        &pool,
        "global",
        "Global",
        &format!("location_type = '{ANYWHERE}'"),
    )
    .await;
    add_event(&pool, "online-event", "Online event", 1, "also_online = 1").await;
    add_event(&pool, "in-person", "In person", 1, "").await;

    sqlx::query("INSERT INTO project_tags (project_id, tag) VALUES ('tagged', 'Birds')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO event_tags (event_id, tag) VALUES ('in-person', 'birds')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO choice_assignments (target, list, value) VALUES ('plain', ?, 'citizen-science')")
        .bind(ChoiceList::Activity)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO regions (region_id, name, digest) VALUES (85, ?, '')")
        .bind(USA_REGION)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO project_regions (project_id, region_id) VALUES ('in-usa', 85)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO event_regions (event_id, region_id) VALUES ('in-person', 85)")
        .execute(&pool)
        .await
        .unwrap();

    let sorted = |mut slugs: Vec<String>| {
        slugs.sort();
        slugs
    };
    let search = |query: FinderQuery| {
        let pool = pool.clone();
        async move { sorted(found(&pool, &query).await) }
    };

    check!(
        search(FinderQuery {
            tag: "BIRDS".into(),
            ..FinderQuery::default()
        })
        .await
            == ["in-person", "tagged"]
    );
    check!(
        search(FinderQuery {
            sdg: "sdg_2".into(),
            ..FinderQuery::default()
        })
        .await
            == ["tagged"]
    );
    check!(
        search(FinderQuery {
            activity: vec!["citizen-science".into()],
            ..FinderQuery::default()
        })
        .await
            == ["plain"]
    );
    check!(
        search(FinderQuery {
            filters: vec![Filter::WithinUsa],
            ..FinderQuery::default()
        })
        .await
            == ["global", "in-person", "in-usa"]
    );
    check!(
        search(FinderQuery {
            filters: vec![Filter::OutsideUsa],
            ..FinderQuery::default()
        })
        .await
            == ["abroad", "global"]
    );
    check!(
        search(FinderQuery {
            filters: vec![Filter::Online],
            projects: false,
            ..FinderQuery::default()
        })
        .await
            == ["online-event"]
    );
}

#[tokio::test]
async fn the_most_recently_updated_come_first_unless_asked_otherwise() {
    let pool = database(None).await;

    add_project(&pool, "old", "Old", "created = '2020-01-01T00:00:00Z'").await;
    add_project(&pool, "new", "New", "created = '2025-01-01T00:00:00Z'").await;
    add_project(
        &pool,
        "edited",
        "Edited",
        "created = '2019-01-01T00:00:00Z'",
    )
    .await;
    sqlx::query("INSERT INTO page_last_changes (target_id, changed) VALUES ('edited', '2026-06-01T00:00:00Z')")
        .execute(&pool)
        .await
        .unwrap();

    check!(found(&pool, &FinderQuery::default()).await == ["edited", "new", "old"]);

    let oldest = FinderQuery {
        sort: Sort::Created,
        ..FinderQuery::default()
    };
    check!(found(&pool, &oldest).await == ["edited", "old", "new"]);
}

#[test]
fn asking_for_what_only_a_project_can_be_finds_no_events() {
    let only = |query: FinderQuery| query.only_projects();

    check!(!only(FinderQuery::default()));
    check!(only(FinderQuery {
        activity: vec!["citizen-science".into()],
        ..FinderQuery::default()
    }));
    check!(only(FinderQuery {
        sdg: "SDG_13".into(),
        ..FinderQuery::default()
    }));
    for filter in Filter::ALL {
        let expected = !matches!(
            filter,
            Filter::Online | Filter::WithinUsa | Filter::OutsideUsa | Filter::AllStatuses
        );
        check!(
            only(FinderQuery {
                filters: vec![filter],
                ..FinderQuery::default()
            }) == expected,
            "{filter:?}"
        );
    }
}

#[tokio::test]
async fn a_search_only_a_project_can_answer_lists_no_events() {
    let pool = database(None).await;

    add_project(&pool, "outdoors", "Outdoors", "outdoors = 1, indoors = 0").await;
    add_event(&pool, "event", "Event", 1, "").await;

    let query = FinderQuery {
        filters: vec![Filter::OnlyOutdoors],
        ..FinderQuery::default()
    };
    check!(found(&pool, &query).await == ["outdoors"]);

    let topic_only = FinderQuery::default();
    check!(found(&pool, &topic_only).await.len() == 2);
}

#[tokio::test]
async fn what_can_be_done_indoors_may_also_be_done_outdoors() {
    let pool = database(None).await;

    add_project(&pool, "in", "In", "outdoors = 0, indoors = 1").await;
    add_project(&pool, "out", "Out", "outdoors = 1, indoors = 0").await;
    add_project(&pool, "both", "Both", "outdoors = 1, indoors = 1").await;
    add_project(&pool, "neither", "Neither", "outdoors = 0, indoors = 0").await;

    for (filter, expected) in [
        (Filter::Indoors, ["both", "in"].as_slice()),
        (Filter::Outdoors, &["both", "out"]),
        (Filter::OnlyOutdoors, &["out"]),
    ] {
        let query = FinderQuery {
            filters: vec![filter],
            ..FinderQuery::default()
        };
        let mut slugs = found(&pool, &query).await;
        slugs.sort();
        check!(slugs == expected, "{filter:?}");
    }
}

/// Projects taken part in each way, named for it, with the timing and
/// place each has, as orrery's finder tests have them.
async fn ways_of_taking_part(pool: &SqlitePool) {
    let any = format!("location_type = '{ANYWHERE}'");
    add_project(
        pool,
        "online",
        "Online",
        &format!("take_part_online = 1, {any}"),
    )
    .await;
    add_project(
        pool,
        "kitchen",
        "Kitchen",
        &format!("take_part_at_home = 1, take_part_when = 'anytime', {any}"),
    )
    .await;
    // Outdoors anywhere, but only in season.
    add_project(
        pool,
        "fireflies",
        "Fireflies",
        &format!("take_part_outdoors = 1, take_part_when = 'season', {any}"),
    )
    .await;
    // Only at a place, though anywhere in the world.
    add_project(
        pool,
        "museums",
        "Museums",
        &format!("take_part_at_a_place = 1, {any}"),
    )
    .await;
    // At home, but only near a point.
    add_project(
        pool,
        "backyard",
        "Backyard",
        &format!("take_part_at_home = 1, {}", point(NYC.0, NYC.1)),
    )
    .await;
    // Saying nothing of how or when: no barrier it's said.
    add_project(pool, "unsaid", "Unsaid", &any).await;
}

#[tokio::test]
async fn from_home_finds_what_is_done_online_or_at_home() {
    let pool = database(None).await;
    ways_of_taking_part(&pool).await;
    let query = FinderQuery {
        filters: vec![Filter::FromHome],
        ..FinderQuery::default()
    };
    let mut slugs = found(&pool, &query).await;
    slugs.sort();
    check!(slugs == ["backyard", "kitchen", "online"]);
}

#[tokio::test]
async fn anywhere_anytime_finds_what_has_no_barrier_said() {
    let pool = database(None).await;
    ways_of_taking_part(&pool).await;
    let query = FinderQuery {
        filters: vec![Filter::AnywhereAnytime],
        ..FinderQuery::default()
    };
    let mut slugs = found(&pool, &query).await;
    slugs.sort();
    check!(slugs == ["kitchen", "online", "unsaid"]);
}

#[tokio::test]
async fn a_search_near_a_place_can_list_anywhere_anytime_apart() {
    let pool = database(None).await;
    ways_of_taking_part(&pool).await;
    let near = from_nyc();
    check!(near.is_placed());
    let rest = FinderQuery {
        leave_out_anywhere_anytime: true,
        ..near.clone()
    };
    let mut slugs = found(&pool, &rest).await;
    slugs.sort();
    check!(slugs == ["backyard", "fireflies", "museums"]);

    let group = near.anywhere_anytime();
    check!(!group.is_placed());
    check!(group.filters == [Filter::AnywhereAnytime]);
    // Its address names the filter, and nothing of the place.
    check!(group.params() == [("filters", "14".to_owned())]);
    let mut slugs = found(&pool, &group).await;
    slugs.sort();
    check!(slugs == ["kitchen", "online", "unsaid"]);
}

#[tokio::test]
async fn in_person_keeps_what_is_taken_part_in_somewhere() {
    let pool = database(None).await;
    add_project(&pool, "outside", "Outside", "in_person = 1").await;
    add_project(&pool, "online", "Online", "entirely_online = 1").await;
    add_event(&pool, "venue", "Venue", 1, "").await;
    add_event(&pool, "webinar", "Webinar", 1, "entirely_online = 1").await;

    let query = FinderQuery {
        in_person: true,
        ..FinderQuery::default()
    };
    let mut listed = found(&pool, &query).await;
    listed.sort();
    check!(listed == ["outside", "venue"]);
    check!(!query.params().iter().any(|(name, _)| *name == "in_person"));
}
