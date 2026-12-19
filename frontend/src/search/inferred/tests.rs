use assert2::check;
use serde_json::json;

use super::{ask::answered, *};
use crate::{
    audience::tests::{audience_values, bands},
    search::{params::FinderParams, query::Sort, view::address},
};

/// What the model would answer for `typed`, given what's set: the rest
/// unset.
fn reading(typed: &str, set: serde_json::Value) -> Reading {
    let mut answer = json!({
        "keywords": typed,
        "youngest": 0,
        "oldest": 0,
        "setting": "any",
        "country": "any",
        "states": [],
        "features": [],
        "place": "",
        "near_me": false,
        "what": "both",
    });
    for (field, value) in set.as_object().unwrap() {
        answer[field] = value.clone();
    }
    answered(answer, typed)
}

fn lists() -> ChoiceLists {
    ChoiceLists::of(audience_values())
}

/// The search at `address`'s query, as the finder reads it.
fn at(query: &str) -> FinderQuery {
    FinderParams::parse(query).page_query(&lists())
}

/// The search the form sends with `typed`, as the finder reads it.
fn sent(typed: &str) -> FinderQuery {
    at(&format!("phrase={}&infer=1", urlencoding::encode(typed)))
}

fn raleigh() -> Location {
    Location {
        name: "Raleigh, NC, USA".into(),
        point: Some(common::message::location::Point {
            longitude: -78.64,
            latitude: 35.78,
        }),
    }
}

const DARLENES: &str = "outdoor projects for kids about butterflies near Raleigh";

fn darlenes_reading() -> Reading {
    reading(
        DARLENES,
        json!({
            "keywords": "butterflies",
            "youngest": 6,
            "oldest": 12,
            "setting": "outdoors",
            "place": "Raleigh",
        }),
    )
}

fn darlenes_search() -> FinderQuery {
    applied(
        &darlenes_reading(),
        sent(DARLENES),
        &bands(),
        Some(raleigh()),
    )
}

#[test]
fn what_is_read_becomes_the_search() {
    let read = darlenes_search();

    check!(read.phrase == "butterflies");
    check!(read.filters == [Filter::Outdoors]);
    check!(read.audience == ["ages-6-9", "ages-10-12"]);
    check!(read.location == "Raleigh, NC, USA");
    check!(read.longitude == Some(-78.64));
    check!(read.sort == Sort::Phrase);
    check!(
        read.inferred
            == Some(Inferred {
                typed: DARLENES.into(),
                filters: vec![Filter::Outdoors],
                audience: vec!["ages-6-9".into(), "ages-10-12".into()],
                place: Some("Raleigh, NC, USA".into()),
                ..Inferred::default()
            })
    );
}

#[test]
fn the_search_read_has_an_address_of_its_own() {
    let read = darlenes_search();
    let address = address("", &read.params());
    let parsed = at(address.trim_start_matches('?'));

    check!(parsed.inferred == read.inferred);
    check!(parsed.phrase == read.phrase);
    check!(parsed.filters == read.filters);
    check!(parsed.audience == read.audience);
    check!(parsed.location == read.location);
    check!(parsed.params() == read.params());
}

/// Orrery's addresses name an age band read from the words by its id.
#[test]
fn an_age_read_may_be_named_by_orrerys_id() {
    let parsed = at("phrase=butterflies&audience=111&typed=kids+butterflies&inferred=audience-111");
    check!(
        parsed.inferred
            == Some(Inferred {
                typed: "kids butterflies".into(),
                audience: vec!["ages-6-9".into()],
                ..Inferred::default()
            })
    );
}

#[test]
fn the_words_as_typed_are_the_search_without_what_was_read() {
    let mut sent = sent(DARLENES);
    // Chosen, not read.
    sent.filters.push(Filter::MobileApp);
    let read = applied(&darlenes_reading(), sent.clone(), &bands(), Some(raleigh()));
    let typed = read.as_typed();

    check!(typed.phrase == DARLENES);
    check!(typed.filters == [Filter::MobileApp]);
    check!(typed.audience.is_empty());
    check!(typed.location.is_empty());
    check!(typed.longitude.is_none());
    check!(typed.inferred.is_none());
    check!(typed.params() == sent.params());
}

#[test]
fn taking_away_what_was_read_takes_it_out_of_the_address() {
    let mut read = darlenes_search();
    read.filters.clear();
    let params = read.params();

    check!(!params.contains(&("inferred", "filters-12".to_owned())));
    check!(params.contains(&("inferred", "audience-ages-6-9".to_owned())));
    check!(params.contains(&("typed", DARLENES.to_owned())));

    // Nor is it put back when the words as typed are searched.
    let parsed = at(address("", &params).trim_start_matches('?'));
    check!(parsed.as_typed().filters.is_empty());
}

#[test]
fn what_the_visitor_chose_stands() {
    let typed = "bird counts outside the US for teens";
    let mut sent = sent(typed);
    sent.filters.push(Filter::WithinUsa);
    sent.location = "Ohio".into();
    let read = applied(
        &reading(
            typed,
            json!({
                "keywords": "bird counts",
                "youngest": 13,
                "oldest": 17,
                "country": "outside_usa",
                "place": "Kenya",
            }),
        ),
        sent,
        &bands(),
        Some(raleigh()),
    );

    check!(read.filters == [Filter::WithinUsa]);
    check!(read.location == "Ohio");
    check!(read.audience == ["ages-13-17"]);
    check!(
        read.inferred
            .as_ref()
            .is_some_and(|inferred| inferred.place.is_none())
    );
}

#[test]
fn a_search_with_nothing_to_read_is_searched_as_typed() {
    let sent = sent("monarch butterflies");
    let read = applied(
        &reading("monarch butterflies", json!({"keywords": "monarch"})),
        sent.clone(),
        &bands(),
        None,
    );
    check!(read.inferred.is_none());
    check!(read.params() == sent.params());
}

#[test]
fn every_word_can_be_read_as_a_filter() {
    let typed = "things to do outside with my kids";
    let read = applied(
        &reading(
            typed,
            json!({"keywords": "", "youngest": 6, "oldest": 12, "setting": "outdoors"}),
        ),
        sent(typed),
        &bands(),
        None,
    );
    check!(read.phrase.is_empty());
    check!(read.sort_meant() == read.usual_sort());
    check!(read.as_typed().sort_meant() == Sort::Phrase);
}

#[test]
fn events_are_read_only_when_the_visitor_has_left_both() {
    let typed = "bioblitz events this weekend";
    let answer = || reading(typed, json!({"keywords": "bioblitz", "what": "events"}));

    let read = applied(&answer(), sent(typed), &bands(), None);
    check!(!read.projects);
    check!(read.events);
    check!(
        read.inferred
            .as_ref()
            .is_some_and(|inferred| inferred.projects_left_out)
    );
    check!(read.as_typed().projects);

    let mut events_left_out = sent(typed);
    events_left_out.events = false;
    let read = applied(&answer(), events_left_out.clone(), &bands(), None);
    check!(read.inferred.is_none());
    check!(read.params() == events_left_out.params());
}

#[test]
fn ages_for_everyone_narrow_nothing() {
    let all = reading("for all ages", json!({"youngest": 0, "oldest": 0}));
    check!(all.ages(&bands()).is_empty());
    let from_birth = reading("anyone", json!({"youngest": 1, "oldest": 0}));
    check!(from_birth.ages(&bands()).is_empty());
    let backwards = reading("odd", json!({"youngest": 30, "oldest": 12}));
    check!(backwards.ages(&bands()).is_empty());
    let seniors = reading("for seniors", json!({"youngest": 65}));
    check!(seniors.ages(&bands()) == ["ages-65"]);
}

#[test]
fn the_model_may_leave_words_out_but_add_none() {
    let read = reading(
        "Monarch butterflies, at home!",
        json!({"keywords": "Monarch caterpillars butterflies,", "setting": "FROM_HOME"}),
    );
    check!(read.keywords == "Monarch butterflies");
    check!(read.filters == [Filter::FromHome]);
}

#[test]
fn the_models_choices_are_the_finders_filters() {
    let read = reading(
        "phone apps for classrooms in the US",
        json!({
            "keywords": "",
            "country": "usa",
            "features": ["smartphone_app", "classroom_materials", "smartphone_app"],
            "what": "Projects",
        }),
    );
    check!(
        read.filters
            == [
                Filter::WithinUsa,
                Filter::MobileApp,
                Filter::ClassroomMaterials
            ]
    );
    check!(read.what == ask::What::Projects);
}

/// An older address's bare `location` names no place, so marks none as
/// read.
#[test]
fn an_unnamed_place_read_is_none() {
    let parsed = at("phrase=moths&location=Ohio&typed=moths+in+ohio&inferred=location");
    check!(
        parsed
            .inferred
            .is_some_and(|inferred| inferred.place.is_none())
    );
}

/// What the form sends back from the page of `read`, with `phrase` in its
/// search box and `changed` done to it, as the page reads it; and the words
/// it says were read.
fn sent_back(
    read: &FinderQuery,
    phrase: &str,
    changed: impl FnOnce(&mut FinderQuery),
) -> (FinderQuery, String) {
    let mut form = read.clone();
    changed(&mut form);
    form.phrase = phrase.to_owned();
    let query = at(address("", &form.params()).trim_start_matches('?'));
    (query, read.phrase.clone())
}

#[test]
fn the_same_words_sent_again_keep_what_was_read() {
    let read = darlenes_search();
    let (form, read_as) = sent_back(&read, "butterflies", |form| {
        form.filters.push(Filter::MobileApp);
    });
    let ToRead::AsItIs(query) = to_read(form, &read_as) else {
        panic!("the same words shouldn't be read again");
    };
    check!(query.filters == [Filter::Outdoors, Filter::MobileApp]);
    check!(query.inferred == read.inferred);
}

#[test]
fn new_words_lose_what_the_old_ones_supplied() {
    let read = darlenes_search();
    let (form, read_as) = sent_back(&read, "water in washington state", |form| {
        form.filters.push(Filter::MobileApp);
    });
    let ToRead::Words(query) = to_read(form, &read_as) else {
        panic!("new words should be read");
    };
    check!(query.phrase == "water in washington state");
    check!(query.filters == [Filter::MobileApp]);
    check!(query.audience.is_empty());
    check!(query.location.is_empty());
    check!(query.longitude.is_none());
    check!(query.inferred.is_none());
}

#[test]
fn a_place_the_visitor_gives_is_theirs() {
    let read = darlenes_search();
    let (form, read_as) = sent_back(&read, "moths", |form| {
        form.location = "Durham, NC, USA".into();
        form.longitude = Some(-78.9);
        form.latitude = Some(36.0);
        form.filters.clear();
    });
    check!(
        form.inferred
            .as_ref()
            .is_some_and(|inferred| inferred.place.is_none())
    );
    let ToRead::Words(query) = to_read(form, &read_as) else {
        panic!("new words should be read");
    };
    check!(query.location == "Durham, NC, USA");
    check!(query.longitude == Some(-78.9));
    check!(query.audience.is_empty());
}

#[test]
fn quote_marks_are_no_place() {
    check!(
        reading("bird", json!({"place": "\"\""}))
            .place_named()
            .is_empty()
    );
    check!(
        reading("bird", json!({"place": " “” "}))
            .place_named()
            .is_empty()
    );
    check!(reading("bird", json!({"place": "Raleigh"})).place_named() == "Raleigh");
}

#[test]
fn a_region_is_its_states() {
    let typed = "pigeons on the west coast";
    let reading = || {
        reading(
            typed,
            json!({"keywords": "pigeons", "states": ["CA", "OR", "WA", "or", "XX"], "country": "usa"}),
        )
    };
    let read = applied(&reading(), sent(typed), &bands(), None);

    check!(read.phrase == "pigeons");
    check!(read.states == ["CA", "OR", "WA"]);
    // The states are the United States already.
    check!(read.filters.is_empty());

    let parsed = at(address("", &read.params()).trim_start_matches('?'));
    check!(parsed.states == read.states);
    check!(parsed.inferred == read.inferred);

    let typed_again = read.as_typed();
    check!(typed_again.states.is_empty());
    check!(typed_again.phrase == typed);

    // Outside the United States, chosen, stands.
    let mut outside = sent(typed);
    outside.filters.push(Filter::OutsideUsa);
    let read = applied(&reading(), outside, &bands(), None);
    check!(read.states.is_empty());
}
