use std::collections::HashMap;

use assert2::check;
use sqlx::SqlitePool;

use super::*;
use crate::{
    project::location::{AT_AN_ADDRESS, IN_A_RANGE},
    search::fixtures::{add_event, add_project, falls_in, point, square},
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
fn ranking_runs_tier_popularity_location_phrase_then_the_requested_sort() {
    let query = FinderQuery {
        phrase: "bird".into(),
        location: "New Jersey".into(),
        filters: vec![Filter::Affiliate],
        ..FinderQuery::default()
    };

    check!(
        query.ranks()
            == vec![
                Rank::Tier,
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
    check!(
        bird.ranks()
            == vec![
                Rank::Tier,
                Rank::ExactName,
                Rank::Phrase,
                Rank::TermsMatched,
                Rank::Relevance,
                Rank::Requested(Sort::Phrase)
            ]
    );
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

    let Some(Place::States(states)) = query.place() else {
        panic!("{:?} is no state", query.place());
    };
    check!(states.iter().map(|state| state.code).collect::<Vec<_>>() == ["NJ"]);
}

/// A place narrows a search of events alone as it does any other: what the
/// AI search filters read as events near a place is near it.
#[test]
fn a_search_of_events_alone_is_centred_too() {
    let query = FinderQuery {
        phrase: "bird".into(),
        location: "New Jersey".into(),
        longitude: Some(-78.64),
        latitude: Some(35.78),
        filters: vec![Filter::Affiliate],
        projects: false,
        ..FinderQuery::default()
    };

    let new_jersey = us_states::state("NJ").unwrap();
    check!(query.place() == Some(Place::States(vec![new_jersey])));
    check!(
        query.ranks()
            == vec![
                Rank::Tier,
                Rank::Area,
                Rank::Requested(Sort::UpdatedDescending)
            ]
    );
}

#[test]
fn the_states_chosen_and_the_one_located_are_searched_once_each() {
    let query = FinderQuery {
        location: "California".into(),
        states: vec!["OR", "CA"],
        ..FinderQuery::default()
    };
    let codes = |states: Vec<&UsState>| states.iter().map(|state| state.code).collect::<Vec<_>>();
    check!(codes(query.states_in()) == ["OR", "CA"]);
    let Some(Place::States(states)) = query.place() else {
        panic!("{:?} is no state", query.place());
    };
    check!(codes(states) == ["OR", "CA"]);
}

#[test]
fn a_point_is_searched_from_within_the_states_chosen() {
    let query = FinderQuery {
        location: "Portland, OR, USA".into(),
        longitude: Some(-122.68),
        latitude: Some(45.52),
        states: vec!["OR", "WA"],
        ..FinderQuery::default()
    };
    check!(
        query.place()
            == Some(Place::Point {
                longitude: -122.68,
                latitude: 45.52
            })
    );
    check!(query.states_in().len() == 2);
}

#[test]
fn a_name_holding_the_phrase_has_its_last_word_at_the_start_of_one() {
    check!(phrase_prefix("pollin") == r#""pollin"*"#);
    check!(phrase_prefix("birds") == r#""bird"*"#);
    check!(phrase_prefix("rain gauges") == r#""rain gauge"*"#);
}

#[test]
fn fts_operators_in_a_phrase_are_taken_literally() {
    check!(phrase_prefix(r#"say "hi" OR"#) == r#""say ""hi"" OR"*"#);
    check!(phrase_prefix("s") == r#""s"*"#);
}

#[test]
fn a_name_holding_a_phrase_with_synonyms_holds_any_of_them() {
    let query = FinderQuery {
        phrase: "Osher".into(),
        ..FinderQuery::default()
    };
    check!(query.name_phrase() == r#"("osher"* OR "olli"* OR "lifelong learning"*)"#);

    let owls = FinderQuery {
        phrase: "owls".into(),
        ..FinderQuery::default()
    };
    check!(owls.name_phrase() == r#""owl"*"#);
}

#[test]
fn the_tiers_are_best_in_the_order_declared() {
    check!(Tier::All < Tier::AllPrefix);
    check!(Tier::AllPrefix < Tier::Most);
    check!(Tier::Most < Tier::MostPrefix);
    for tier in Tier::ORDER {
        check!(Tier::of_number(tier.number()) == Some(tier));
    }
    check!(Tier::of_number(0) == None);
}

#[test]
fn half_the_terms_rounded_up_reach_the_tiers_that_need_not_all() {
    check!(Tier::most(1) == 1);
    check!(Tier::most(2) == 1);
    check!(Tier::most(3) == 2);
    check!(Tier::most(4) == 2);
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

    falls_in(&pool, "trenton", "New Jersey").await;
    falls_in(&pool, "jersey-shore", "New Jersey").await;
    falls_in(&pool, "fresno", "California").await;
    falls_in(&pool, "hybrid", "California").await;

    let query = FinderQuery {
        location: "New Jersey".into(),
        ..FinderQuery::default()
    };

    check!(found(&pool, &query).await == ["trenton", "jersey-shore", "hybrid", "online"]);
}

#[tokio::test]
async fn states_keep_what_is_inside_any_of_them_or_online() {
    let pool = database(None).await;

    add_project(&pool, "trenton", "Trenton", &point(40.22, -74.76)).await;
    add_project(&pool, "fresno", "Fresno", &point(36.74, -119.79)).await;
    add_project(&pool, "denver", "Denver", &point(39.74, -104.99)).await;
    add_project(&pool, "online", "Online", "entirely_online = 1").await;
    falls_in(&pool, "trenton", "New Jersey").await;
    falls_in(&pool, "fresno", "California").await;
    falls_in(&pool, "denver", "Colorado").await;

    let query = FinderQuery {
        states: vec!["NJ", "CA"],
        ..FinderQuery::default()
    };

    let mut listed = found(&pool, &query).await;
    // Online, which is in every state, is the least local.
    check!(listed.pop().as_deref() == Some("online"));
    listed.sort();
    check!(listed == ["fresno", "trenton"]);
}

#[tokio::test]
async fn a_search_of_events_alone_keeps_to_its_place() {
    let pool = database(None).await;

    add_event(&pool, "fresno", "In Fresno", 2, &point(36.74, -119.79)).await;
    add_event(&pool, "london", "In London", 2, &point(51.5, -0.12)).await;
    falls_in(&pool, "fresno", "California").await;

    let query = FinderQuery {
        states: vec!["CA"],
        projects: false,
        ..FinderQuery::default()
    };

    check!(found(&pool, &query).await == ["fresno"]);
}

/// A state lists what falls in its region, as the region cache has it, not
/// what's in its bounding box: Evansville, Indiana, is in Kentucky's.
#[tokio::test]
async fn a_state_lists_what_falls_in_it_not_what_is_in_its_box() {
    let pool = database(None).await;

    add_project(&pool, "evansville", "Evansville", &point(37.97, -87.57)).await;
    falls_in(&pool, "evansville", "Indiana").await;

    let kentucky = FinderQuery {
        states: vec!["KY"],
        ..FinderQuery::default()
    };
    check!(found(&pool, &kentucky).await.is_empty());

    let indiana = FinderQuery {
        location: "Indiana".into(),
        ..FinderQuery::default()
    };
    check!(found(&pool, &indiana).await == ["evansville"]);
}

/// A search sent with a button has its words finished: "rocks" means rocks,
/// not "rocket", and "pollin" finds nothing.
#[tokio::test]
async fn a_finished_search_matches_whole_words_only() {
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
    check!(found(&pool, &pollin).await.is_empty());

    add_project(
        &pool,
        "erratics",
        "Glacial Erratics",
        "description = 'Big rocks left by glaciers.'",
    )
    .await;
    add_project(
        &pool,
        "space",
        "Citizens in Space",
        "description = 'Fly experiments on a rocket.'",
    )
    .await;
    let rocks = FinderQuery {
        phrase: "rocks".into(),
        ..FinderQuery::default()
    };
    check!(found(&pool, &rocks).await == ["erratics"]);
}

/// What the projects and events matched for `search`, read as `typing`
/// says, each with the best tier it reaches and how many terms it has
/// there ([`push_matched_table`]), by slug.
async fn matched_while(
    pool: &SqlitePool,
    search: &str,
    typing: words::Typing,
) -> Vec<(String, Tier, i64)> {
    let mut qb = QueryBuilder::new("WITH ");
    push_matched_table(&mut qb, &words::read(search, typing), None);
    qb.push(" SELECT e.slug, m.tier, m.words FROM matched m JOIN entities e ON e.target = m.id ORDER BY e.slug");
    qb.build()
        .fetch_all(pool)
        .await
        .unwrap()
        .into_iter()
        .map(|row| {
            let tier = Tier::of_number(row.get("tier")).unwrap();
            (row.get("slug"), tier, row.get("words"))
        })
        .collect()
}

/// Only the last word of a search still being typed is found by its start
/// as well as whole: "night rock" finds "Rocket" and "Rocky" as it's typed,
/// "rock night" doesn't, and a finished "rocks" finds neither.
#[tokio::test]
async fn only_the_word_being_typed_is_found_by_its_start() {
    let pool = database(None).await;
    add_project(
        &pool,
        "rocket",
        "Rocket Launch",
        "description = 'Watch at night.'",
    )
    .await;
    add_project(
        &pool,
        "rocky",
        "Rocky Shores",
        "description = 'Tide pools by night.'",
    )
    .await;
    add_project(
        &pool,
        "erratics",
        "Glacial Erratics",
        "description = 'Big rocks left by glaciers.'",
    )
    .await;

    use words::Typing::{Finished, Unfinished};
    let row = |slug: &str, tier, words| (slug.to_owned(), tier, words);
    check!(matched_while(&pool, "rocks", Finished).await == [row("erratics", Tier::All, 1)]);
    check!(
        matched_while(&pool, "rocks", Unfinished).await
            == [
                row("erratics", Tier::All, 1),
                row("rocket", Tier::AllPrefix, 1),
                row("rocky", Tier::AllPrefix, 1),
            ]
    );
    check!(
        matched_while(&pool, "night rock", Unfinished).await
            == [
                row("erratics", Tier::Most, 1),
                row("rocket", Tier::AllPrefix, 2),
                row("rocky", Tier::AllPrefix, 2)
            ]
    );
    // "rock" finds "rocks" whole either way, a form of it.
    check!(
        matched_while(&pool, "rock night", Unfinished).await
            == [
                row("erratics", Tier::Most, 1),
                row("rocket", Tier::Most, 1),
                row("rocky", Tier::Most, 1)
            ]
    );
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
    add_project(&pool, "b-named", "Bird count", "").await;
    add_project(&pool, "c-watch", "Birdwatch", "").await;

    let query = FinderQuery {
        phrase: "bird".into(),
        sort: Sort::Created,
        ..FinderQuery::default()
    };
    // "Birdwatch" has the word only by its start, which a finished search
    // doesn't match.
    check!(found(&pool, &query).await == ["b-named", "a-mention"]);
}

/// Darlene's search: no project has every word, so those with at least
/// half of them are listed, and a rarer word in a name ranks first.
#[tokio::test]
async fn a_search_nothing_has_every_word_of_finds_what_has_most() {
    let pool = database(None).await;

    add_project(
        &pool,
        "a-two",
        "Butterfly count",
        "description = 'An outdoor survey'",
    )
    .await;
    add_project(&pool, "b-one", "Outdoor bird walk", "").await;
    add_project(
        &pool,
        "c-two",
        "Family garden",
        "description = 'Butterflies visit it'",
    )
    .await;

    let query = FinderQuery {
        phrase: "outdoor projects for families involving butterflies".into(),
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    let page = query.page_in(&pool, 1, 100).await.unwrap();
    check!(page.tier == Some(Tier::Most));
    check!(page.total == 2);
    // "families" is in one project of three, "outdoor" and "butterflies"
    // in two: the family garden's name holds the rarer word.
    check!(found(&pool, &query).await == ["c-two", "a-two"]);

    // What has every word comes first, then what has some of them.
    let both = FinderQuery {
        phrase: "outdoor butterflies".into(),
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    let page = both.page_in(&pool, 1, 100).await.unwrap();
    check!(page.tier == Some(Tier::All));
    check!(page.total == 3);
    let tiers: Vec<_> = page
        .hits
        .iter()
        .map(|hit| (hit.slug.as_str(), hit.tier))
        .collect();
    check!(tiers[0] == ("a-two", Some(Tier::All)));
    check!(tiers[1..].iter().all(|(_, tier)| *tier == Some(Tier::Most)));
}

/// Every tier is listed, each result by its best, before any order asked
/// for: the newest with only some of the words come after the oldest with
/// all of them, and what has every word by the start of one before what
/// has only some of the words whole.
#[tokio::test]
async fn every_tier_is_listed_best_first_in_every_order() {
    let pool = database(None).await;

    add_project(
        &pool,
        "a-old-all",
        "Pollinator walk",
        "created = '2019-01-01T00:00:00Z'",
    )
    .await;
    add_project(
        &pool,
        "b-new-some",
        "Walk",
        "created = '2026-01-01T00:00:00Z'",
    )
    .await;
    add_project(
        &pool,
        "c-old-some",
        "Pollinators walking",
        "created = '2025-01-01T00:00:00Z'",
    )
    .await;

    let newest = FinderQuery {
        phrase: "pollinator walk".into(),
        sort: Sort::CreatedDescending,
        ..FinderQuery::default()
    };
    let page = newest.page_in(&pool, 1, 100).await.unwrap();
    check!(page.total == 3);
    check!(page.tier == Some(Tier::All));
    let listed: Vec<_> = page
        .hits
        .iter()
        .map(|hit| (hit.slug.as_str(), hit.tier))
        .collect();
    check!(
        listed
            == [
                ("a-old-all", Some(Tier::All)),
                ("b-new-some", Some(Tier::Most)),
                ("c-old-some", Some(Tier::Most)),
            ]
    );

    // A page further on goes on where the last left off.
    let second = newest.page_in(&pool, 2, 2).await.unwrap();
    check!(second.hits.len() == 1);
    check!(second.hits[0].slug == "c-old-some");

    // Without a phrase, nothing is matched by a tier.
    let all = FinderQuery::default().page_in(&pool, 1, 100).await.unwrap();
    check!(all.tier == None);
    check!(all.hits.iter().all(|hit| hit.tier.is_none()));
}

/// Best match ranks a term in a name above one in the rest of the text, and
/// a rare term above a common one; an order asked for ignores both.
#[tokio::test]
async fn best_match_ranks_rare_terms_and_names_first() {
    let pool = database(None).await;

    add_project(
        &pool,
        "a-survey-name",
        "Survey day",
        "description = 'bees', created = '2026-06-01T00:00:00Z'",
    )
    .await;
    add_project(
        &pool,
        "b-bee-name",
        "Bee day",
        "description = 'a survey', created = '2025-01-01T00:00:00Z'",
    )
    .await;
    add_project(&pool, "c-survey", "Pond", "description = 'survey'").await;
    add_project(&pool, "d-survey", "Lake", "description = 'surveys'").await;

    // Every project says "survey", so it weighs nothing; "bee" is in half.
    // What has only "survey" comes after what has both.
    let best = FinderQuery {
        phrase: "bee survey".into(),
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    check!(best.sort_meant() == Sort::Phrase);
    check!(found(&pool, &best).await[..2] == ["b-bee-name", "a-survey-name"]);

    let newest = FinderQuery {
        sort: Sort::UpdatedDescending,
        ..best
    };
    check!(found(&pool, &newest).await[..2] == ["a-survey-name", "b-bee-name"]);
}

/// A name that is exactly the words typed comes first in best match,
/// whatever its case, accents, apostrophes and punctuation; a name holding
/// more than the words doesn't.
#[tokio::test]
async fn a_name_that_is_the_words_typed_comes_first() {
    let pool = database(None).await;

    add_project(&pool, "a-longer", "Globe at Night Tracker", "").await;
    add_project(
        &pool,
        "b-exact",
        "GLOBE at Night!",
        "created = '2020-01-01T00:00:00Z'",
    )
    .await;
    add_project(&pool, "c-accents", "Café’s Night Globe", "").await;

    let typed = |phrase: &str| FinderQuery {
        phrase: phrase.into(),
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    check!(found(&pool, &typed("globe at  night")).await[0] == "b-exact");
    check!(found(&pool, &typed("cafes night-globe")).await[0] == "c-accents");
}

/// A term's rarity counts what a finder could ever list: a hidden or test
/// project isn't counted, an inactive one is.
#[tokio::test]
async fn a_term_is_as_rare_as_it_is_among_what_could_be_listed() {
    let pool = database(None).await;

    add_project(&pool, "bees", "Bees", "").await;
    add_project(&pool, "complete", "Bees too", "status = 'Complete'").await;
    add_project(&pool, "hidden", "Hidden bees", "status = 'Hidden'").await;
    add_project(&pool, "test", "Test bees", "is_test = 1").await;
    add_project(&pool, "ponds", "Ponds", "").await;

    // Neither word is long enough for a start of its own, so each is as
    // rare matched either way.
    let reading = words::read("bees ponds", words::Typing::Finished);
    let rarity = weights(&pool, &reading).await.unwrap();
    check!(rarity.whole == vec![(3.0f64 / 2.0).ln(), 3.0f64.ln()]);
    check!(rarity.by_start == rarity.whole);

    // By its start, "birds" is had by what has "birding" too, while it's
    // being typed; finished, it's as rare either way.
    add_project(&pool, "birds", "Birds", "").await;
    add_project(&pool, "birding", "Birding", "").await;
    let rarity = weights(&pool, &words::read("birds", words::Typing::Unfinished))
        .await
        .unwrap();
    check!(rarity.whole == vec![5.0f64.ln()]);
    check!(rarity.by_start == vec![(5.0f64 / 2.0).ln()]);
    let rarity = weights(&pool, &words::read("birds", words::Typing::Finished))
        .await
        .unwrap();
    check!(rarity.by_start == rarity.whole);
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

/// The slugs and strength of what `search` matches, by slug
/// ([`push_matched_table`]'s `strong`).
async fn strength(pool: &SqlitePool, search: &str) -> Vec<(String, bool)> {
    let mut qb = QueryBuilder::new("WITH ");
    push_matched_table(&mut qb, &words::read(search, words::Typing::Finished), None);
    qb.push(" SELECT e.slug, m.strong FROM matched m JOIN entities e ON e.target = m.id ORDER BY e.slug");
    qb.build_query_as().fetch_all(pool).await.unwrap()
}

/// A match is strong when every term it has is in its name or in what it
/// says of itself besides its description; a term only in its description
/// makes it weak, a word perhaps in passing. As orrery's test of the same
/// name.
#[tokio::test]
async fn a_match_only_its_description_makes_is_weak() {
    let pool = database(None).await;
    add_project(
        &pool,
        "runes",
        "Rocks & Runes",
        "description = 'Find runes.'",
    )
    .await;
    add_project(
        &pool,
        "erratics",
        "Glacial Erratics",
        "goal = 'Photograph erratic rocks.', description = 'Boulders the ice left.'",
    )
    .await;
    add_project(
        &pool,
        "macro",
        "MacroBlitz",
        "goal = 'Photograph water insects.', description = 'Turn over a few rocks.'",
    )
    .await;
    add_project(
        &pool,
        "count",
        "Bird Count",
        "goal = 'Count birds.', description = 'Look under rocks for wrens.'",
    )
    .await;

    let strong = |slug: &str, strong: bool| (slug.to_owned(), strong);
    check!(
        strength(&pool, "rocks").await
            == [
                strong("count", false),
                strong("erratics", true),
                strong("macro", false),
                strong("runes", true),
            ]
    );
    // The count's "birds" is in its name, but its "rocks" only in its
    // description: one term in passing makes the match weak.
    check!(
        strength(&pool, "birds rocks").await
            == [
                strong("count", false),
                strong("erratics", true),
                strong("macro", false),
                strong("runes", true),
            ]
    );
    check!(strength(&pool, "birds").await == [strong("count", true)]);
}

/// What the judge is asked about: the weak matches among what the search
/// shows, near its place and apart from it as done anywhere, anytime, the
/// most relevant first.
#[tokio::test]
async fn the_weak_matches_are_those_shown_the_most_relevant_first() {
    let pool = database(None).await;
    let rocks = "description = 'Turn over a few rocks.'";
    let pikas = "description = 'Pikas hide in rocks.'";
    add_project(
        &pool,
        "trenton",
        "Trenton",
        &format!("{rocks}, {}", point(40.22, -74.76)),
    )
    .await;
    add_project(
        &pool,
        "pikas",
        "Pika Watch",
        &format!("{pikas}, {}", point(40.3, -74.7)),
    )
    .await;
    add_project(
        &pool,
        "denver",
        "Denver",
        &format!("{rocks}, {}", point(39.74, -104.99)),
    )
    .await;
    add_project(
        &pool,
        "globe",
        "Globe",
        &format!("{rocks}, location_type = '{ANYWHERE}', take_part_at_a_place = 0"),
    )
    .await;
    add_project(
        &pool,
        "erratics",
        "Erratics",
        &format!("goal = 'rocks', {rocks}, {}", point(40.2, -74.7)),
    )
    .await;
    falls_in(&pool, "trenton", "New Jersey").await;
    falls_in(&pool, "pikas", "New Jersey").await;
    falls_in(&pool, "erratics", "New Jersey").await;
    falls_in(&pool, "denver", "Colorado").await;

    let query = FinderQuery {
        phrase: "rocks pikas".into(),
        states: vec!["NJ"],
        ..FinderQuery::default()
    };
    check!(query.lists_anywhere_apart());
    let now = TimeString::now();
    let weak = weak_matches(&pool, &query.reading(), |qb| {
        push_any_of(qb, &query.shown(), &now)
    })
    .await
    .unwrap();
    // Pika Watch has both words; the rest only "rocks"; Erratics has it in
    // its goal, and Denver isn't shown.
    check!(weak == ["pikas", "globe", "trenton"]);
}

/// What's judged off topic is left out before anything's counted, so the
/// count and the pages agree.
#[tokio::test]
async fn what_is_judged_off_topic_is_left_out_of_the_count_and_the_pages() {
    let pool = database(None).await;
    for slug in ["a", "b", "c"] {
        add_project(&pool, slug, slug, "description = 'Some rocks.'").await;
    }
    let query = FinderQuery {
        phrase: "rocks".into(),
        sort: Sort::Created,
        kept: Kept::AllBut(vec!["b".into()]),
        ..FinderQuery::default()
    };
    let page = query.page_in(&pool, 1, 1).await.unwrap();
    check!(page.total == 2);
    check!(page.hits[0].slug == "a");
    let page = query.page_in(&pool, 2, 1).await.unwrap();
    check!(page.hits[0].slug == "c");

    // What's listed apart is left out of alike.
    check!(query.anywhere_anytime().kept == Kept::AllBut(vec!["b".into()]));
}

/// The judge is asked once for everything the page shows: what it lists,
/// what it lists apart as done anywhere, anytime, and each of those with
/// no value chosen of a list a value is chosen of, which that list's
/// counts are of.
#[test]
fn what_is_judged_is_everything_the_page_shows() {
    let near = FinderQuery {
        phrase: "rocks".into(),
        longitude: Some(-74.0),
        latitude: Some(40.7),
        topic: vec!["geology".into()],
        ..FinderQuery::default()
    };
    let shown = near.shown();
    check!(shown.len() == 4);
    check!(shown[0].leave_out_anywhere_anytime);
    check!(shown[1].has(Filter::AnywhereAnytime));
    check!(shown[2].topic.is_empty() && shown[2].leave_out_anywhere_anytime);
    check!(shown[3].topic.is_empty() && shown[3].has(Filter::AnywhereAnytime));

    let nowhere = FinderQuery {
        phrase: "rocks".into(),
        ..FinderQuery::default()
    };
    check!(nowhere.shown() == vec![nowhere.clone()]);
}

#[test]
fn where_nearness_is_a_sort_it_ranks_first_only_when_asked_for() {
    let near = FinderQuery {
        phrase: "bird".into(),
        longitude: Some(-122.3),
        latitude: Some(47.6),
        place_is_a_sort: true,
        sort: Sort::Phrase,
        ..FinderQuery::default()
    };
    // Best match: how well the words match, nearness breaking ties.
    check!(near.usual_sort() == Sort::Phrase);
    check!(
        near.ranks()
            == vec![
                Rank::Tier,
                Rank::ExactName,
                Rank::Phrase,
                Rank::TermsMatched,
                Rank::Relevance,
                Rank::Distance,
                Rank::Requested(Sort::Phrase)
            ]
    );
    check!(near.params().iter().all(|(name, _)| *name != "ordering"));

    let nearest = FinderQuery {
        sort: Sort::Nearest,
        ..near.clone()
    };
    check!(
        nearest.ranks()
            == vec![
                Rank::Tier,
                Rank::Distance,
                Rank::Phrase,
                Rank::Requested(Sort::Nearest)
            ]
    );
    check!(
        nearest
            .params()
            .contains(&("ordering", "nearest".to_owned()))
    );

    // Newest is newest, wherever the search is.
    let newest = FinderQuery {
        sort: Sort::UpdatedDescending,
        ..near.clone()
    };
    check!(
        newest.ranks()
            == vec![
                Rank::Tier,
                Rank::Phrase,
                Rank::Requested(Sort::UpdatedDescending)
            ]
    );

    // Without words, best match is nearest first, and that's usual.
    let wordless = FinderQuery {
        phrase: String::new(),
        ..near.clone()
    };
    check!(wordless.sort_meant() == Sort::Nearest);
    check!(wordless.usual_sort() == Sort::Nearest);
    check!(wordless.ranks() == vec![Rank::Distance, Rank::Requested(Sort::Nearest)]);
    check!(
        wordless
            .params()
            .iter()
            .all(|(name, _)| *name != "ordering")
    );

    // In states, nearest is the most local first.
    let in_washington = FinderQuery {
        longitude: None,
        latitude: None,
        states: vec!["WA"],
        ..wordless.clone()
    };
    check!(in_washington.ranks() == vec![Rank::Area, Rank::Requested(Sort::Nearest)]);

    // Without a place, nearest is best match.
    let nowhere = FinderQuery {
        longitude: None,
        latitude: None,
        sort: Sort::Nearest,
        ..near.clone()
    };
    check!(nowhere.sort_meant() == Sort::Phrase);

    // Where it isn't a sort, nearness outranks whatever's asked for.
    let elsewhere = FinderQuery {
        place_is_a_sort: false,
        sort: Sort::UpdatedDescending,
        ..near
    };
    check!(
        elsewhere.ranks()
            == vec![
                Rank::Tier,
                Rank::Distance,
                Rank::Phrase,
                Rank::Requested(Sort::UpdatedDescending)
            ]
    );
}

#[tokio::test]
async fn a_distance_keeps_only_what_has_a_place_that_near_the_point() {
    let pool = database(None).await;
    // A tenth of a degree east, near the equator, is 11 km, 6.9 miles.
    let located = |east: f64| {
        format!(
            "location_type = '{AT_AN_ADDRESS}', {}",
            point(1.0, 10.0 + east)
        )
    };
    let area = |west: f64, east: f64| {
        format!(
            "location_type = '{IN_A_RANGE}', regions = MultiPolygonFromText(\
             'MULTIPOLYGON((({w} 0.5, {e} 0.5, {e} 1.5, {w} 1.5, {w} 0.5)))', 4326), {}",
            // Its own point, far off, which its area outranks.
            point(1.0, 20.0),
            w = 10.0 + west,
            e = 10.0 + east,
        )
    };
    add_project(&pool, "near", "Near, 7 miles", &located(0.1)).await;
    add_project(&pool, "middling", "Middling, 21 miles", &located(0.3)).await;
    add_project(&pool, "far", "Far, 69 miles", &located(1.0)).await;
    add_project(&pool, "farther", "Farther, 138 miles", &located(2.0)).await;
    add_project(&pool, "covering", "Covering the point", &area(-0.5, 0.5)).await;
    add_project(&pool, "area-east", "An area 28 miles east", &area(0.4, 0.6)).await;
    add_project(&pool, "online", "Online", "entirely_online = 1").await;
    add_project(
        &pool,
        "anywhere",
        "Anywhere",
        &format!("location_type = '{ANYWHERE}', {}", point(1.0, 10.0)),
    )
    .await;
    add_event(&pool, "event-near", "Event, 3 miles", 2, &located(0.05)).await;
    add_event(
        &pool,
        "event-also-online",
        "Event, 3 miles and online",
        2,
        &format!("{}, also_online = 1", located(0.05)),
    )
    .await;
    add_event(&pool, "event-far", "Event, 69 miles", 2, &located(1.0)).await;

    let within = |within: Option<Within>| FinderQuery {
        longitude: Some(10.0),
        latitude: Some(1.0),
        within,
        ..FinderQuery::default()
    };
    let search = async |query: &FinderQuery| {
        let mut found = found(&pool, query).await;
        found.sort();
        found
    };
    fn sorted(mut slugs: Vec<&str>) -> Vec<&str> {
        slugs.sort();
        slugs
    }

    check!(
        search(&within(Some(Within::Miles10))).await
            == sorted(vec!["near", "covering", "event-near", "event-also-online"])
    );
    check!(
        search(&within(Some(Within::Miles25))).await
            == sorted(vec![
                "near",
                "middling",
                "covering",
                "event-near",
                "event-also-online"
            ])
    );
    check!(
        search(&within(Some(Within::Miles50))).await
            == sorted(vec![
                "near",
                "middling",
                "covering",
                "area-east",
                "event-near",
                "event-also-online"
            ])
    );
    check!(
        search(&within(Some(Within::Miles100))).await
            == sorted(vec![
                "near",
                "middling",
                "far",
                "covering",
                "area-east",
                "event-near",
                "event-also-online",
                "event-far"
            ])
    );
    check!(
        search(&within(None)).await
            == sorted(vec![
                "near",
                "middling",
                "far",
                "farther",
                "covering",
                "area-east",
                "online",
                "anywhere",
                "event-near",
                "event-also-online",
                "event-far"
            ])
    );

    // Without a point, a distance limits nothing.
    let nowhere = FinderQuery {
        within: Some(Within::Miles10),
        ..FinderQuery::default()
    };
    check!(nowhere.within_point() == None);
    check!(search(&nowhere).await.len() == 11);

    // What can be done anywhere, anytime is however far away.
    check!(within(Some(Within::Miles10)).anywhere_anytime().within == None);
}

/// Assign `value` of `list` to the project or event `id`.
async fn assign(pool: &SqlitePool, id: &str, list: ChoiceList, value: &str) {
    sqlx::query("INSERT INTO choice_assignments (target, list, value) VALUES (?, ?, ?)")
        .bind(id)
        .bind(list)
        .bind(value)
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn each_topic_and_activity_counts_what_choosing_it_would_find() {
    let pool = database(None).await;
    let located = |east: f64| point(1.0, 10.0 + east);

    add_project(&pool, "both", "Both Topics", &located(0.1)).await;
    assign(&pool, "both", ChoiceList::Topic, "birds").await;
    assign(&pool, "both", ChoiceList::Topic, "ocean").await;
    assign(&pool, "both", ChoiceList::Activity, "hiking").await;

    add_project(&pool, "first", "First Topic", &located(0.2)).await;
    assign(&pool, "first", ChoiceList::Topic, "birds").await;

    // Listed apart near a place, and counted all the same.
    add_project(
        &pool,
        "anywhere",
        "Anywhere Anytime",
        &format!("location_type = '{ANYWHERE}', take_part_online = 1"),
    )
    .await;
    assign(&pool, "anywhere", ChoiceList::Topic, "ocean").await;
    assign(&pool, "anywhere", ChoiceList::Activity, "hiking").await;

    add_event(&pool, "night", "Night Walk", 3, &located(0.05)).await;
    assign(&pool, "night", ChoiceList::Topic, "birds").await;
    // An event has no activities, whatever's recorded.
    assign(&pool, "night", ChoiceList::Activity, "hiking").await;

    // Unpublished, so counted nowhere.
    add_project(&pool, "draft", "Draft", &located(0.1)).await;
    sqlx::query("UPDATE entities SET publish = 0 WHERE target = 'draft'")
        .execute(&pool)
        .await
        .unwrap();
    assign(&pool, "draft", ChoiceList::Topic, "birds").await;

    let counts =
        async |query: &FinderQuery, facet: Facet| query.counts_in(&pool, facet).await.unwrap();
    let counted = |pairs: &[(&str, u32)]| -> HashMap<String, u32> {
        pairs
            .iter()
            .map(|(slug, count)| ((*slug).to_owned(), *count))
            .collect()
    };
    let near = FinderQuery {
        longitude: Some(10.0),
        latitude: Some(1.0),
        ..FinderQuery::default()
    };
    check!(near.lists_anywhere_apart());

    check!(counts(&near, Facet::Topics).await == counted(&[("birds", 3), ("ocean", 2)]));
    check!(counts(&near, Facet::Activities).await == counted(&[("hiking", 2)]));

    // A topic chosen, the topics count as though none were, since choosing
    // another adds what it finds; the activities count what the topic
    // finds.
    let ocean = FinderQuery {
        topic: vec!["ocean".into()],
        ..near.clone()
    };
    check!(counts(&ocean, Facet::Topics).await == counted(&[("birds", 3), ("ocean", 2)]));
    check!(counts(&ocean, Facet::Activities).await == counted(&[("hiking", 2)]));

    let birds = FinderQuery {
        topic: vec!["birds".into()],
        ..near
    };
    check!(counts(&birds, Facet::Activities).await == counted(&[("hiking", 1)]));
}

#[tokio::test]
async fn only_strong_matches_are_enough_to_find_anything_without_asking() {
    let pool = database(None).await;
    add_project(
        &pool,
        "described",
        "Pond Life",
        "description = 'Some rocks.'",
    )
    .await;
    let rocks = FinderQuery {
        phrase: "rocks".into(),
        ..FinderQuery::default()
    };
    // Found, but only through its description, which a judge might leave
    // out.
    check!(found(&pool, &rocks).await == ["described"]);
    check!(!rocks.finds_anything(&pool).await.unwrap());

    add_project(&pool, "named", "Rocks of Ages", "").await;
    check!(rocks.finds_anything(&pool).await.unwrap());

    // What's anywhere, anytime counts, though it's listed apart.
    let near = FinderQuery {
        phrase: "lichen".into(),
        longitude: Some(10.0),
        latitude: Some(1.0),
        ..FinderQuery::default()
    };
    check!(!near.finds_anything(&pool).await.unwrap());
    add_project(
        &pool,
        "lichen",
        "Lichen Watch",
        &format!("location_type = '{ANYWHERE}', take_part_online = 1"),
    )
    .await;
    check!(near.finds_anything(&pool).await.unwrap());
}
