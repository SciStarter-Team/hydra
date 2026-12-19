use assert2::check;
use poem::{Request, http::Method};

use super::*;
use crate::{
    search::{
        fixtures::{add_event, add_project},
        words::{Typing, read},
    },
    test_db::database,
};

fn finished(search: &str) -> Reading {
    read(search, Typing::Finished)
}

#[test]
fn a_key_is_the_same_whichever_form_was_typed() {
    let key = |search: &str| key(&finished(search));
    check!(key("rocks") == key("rock"));
    check!(key("rocks frogs") == key("frog rock"));
    check!(key("rocks") != key("frogs"));
    check!(key("bird watching") == key("birding"));
}

/// As the model is shown them: words as typed, synonym groups as their
/// entries.
#[test]
fn the_terms_are_shown_as_typed_and_as_entries() {
    check!(shown_terms(&finished("rocks Frogs")) == "rocks, frogs");
    check!(shown_terms(&finished("osher")) == "osher or olli or lifelong learning");
}

#[test]
fn the_excerpt_is_the_sentences_with_a_term() {
    let reading = finished("rocks");
    let description = "MacroBlitz finds water insects. Scoop a net or turn over a few rocks! \
                       Upload photos.\nRocky shores aren't it.";
    check!(excerpt(description, &reading) == "Scoop a net or turn over a few rocks!");
    check!(excerpt("Nothing here.", &reading) == "Nothing here.");

    // A form of the word, and a synonym's words together, count.
    check!(
        excerpt(
            "One rock. Two. Lifelong learning here.",
            &finished("rocks osher")
        ) == "One rock. … Lifelong learning here."
    );
}

#[test]
fn a_long_excerpt_is_cut() {
    let reading = finished("rock");
    let long = format!("A rock {}.", "very ".repeat(100));
    let cut = excerpt(&long, &reading);
    check!(cut.chars().count() == EXCERPT);
    check!(cut.ends_with('…'));
}

#[test]
fn sentences_end_at_their_stop_or_the_line() {
    let found: Vec<&str> = sentences("One. Two 3.5 three!\nFour? Five").collect();
    check!(found == ["One.", "Two 3.5 three!", "Four?", "Five"]);
}

#[test]
fn a_candidate_is_shown_by_its_name_what_it_is_about_and_its_excerpt() {
    let said = Said {
        id: "macro".into(),
        name: " MacroBlitz ".into(),
        about: vec![
            "Find water insects".into(),
            " ".into(),
            "Photograph them".into(),
        ],
        description: "Bugs live here. Turn over a few rocks.".into(),
    };
    check!(
        shown(&said, &finished("rocks"))
            == "MacroBlitz\nAbout: Find water insects; Photograph them\n\
                Description: Turn over a few rocks."
    );

    // Nothing said of what it's about leaves that out.
    let said = Said {
        about: vec![String::new()],
        ..said
    };
    check!(shown(&said, &finished("rocks")) == "MacroBlitz\nDescription: Turn over a few rocks.");
}

#[test]
fn the_question_numbers_the_candidates_from_one() {
    check!(
        question("rocks", &["A\nDescription: a.", "B\nDescription: b."])
            == "Search terms: rocks\n\nCandidates:\n\n1. A\nDescription: a.\n\n2. B\nDescription: b.\n"
    );
}

/// A verdict counts only while the instructions and what the model was
/// shown are the same.
#[test]
fn a_digest_is_of_what_was_shown() {
    check!(digest("MacroBlitz") == digest("MacroBlitz"));
    check!(digest("MacroBlitz") != digest("MacroBlitz!"));
    check!(digest("MacroBlitz").len() == 64);
}

#[test]
fn the_answer_names_what_is_off_topic_by_number() {
    let candidate = |id: &str| Candidate {
        id: id.into(),
        shown: String::new(),
        digest: format!("digest of {id}"),
    };
    let chunk = [candidate("a"), candidate("b"), candidate("c")];
    let judged = TimeString::now();
    // 7 is nobody's number, and 0 isn't one.
    let answer = Answer {
        off_topic: vec![2, 7, 0],
    };
    let verdicts = verdicts_of(&chunk, &answer, judged.clone());
    let on_topic: Vec<(&str, bool)> = verdicts
        .iter()
        .map(|verdict| (verdict.entity_id.as_str(), verdict.on_topic))
        .collect();
    check!(on_topic == [("a", true), ("b", false), ("c", true)]);
    check!(verdicts[1].digest == "digest of b");
    check!(verdicts.iter().all(|verdict| verdict.judged == judged));
}

#[test]
fn only_a_click_is_judged() {
    let judges = |headers: &[(&str, &str)]| {
        let mut req = Request::builder().method(Method::GET);
        for (name, value) in headers {
            req = req.header(*name, *value);
        }
        matches!(Judge::of(&req.finish(), None, None), Judge::For(_))
    };
    let firefox = (
        "User-Agent",
        "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0",
    );
    check!(judges(&[firefox]));
    check!(!judges(&[firefox, ("Sec-Purpose", "prefetch")]));
    check!(!judges(&[("User-Agent", "Googlebot/2.1")]));
}

/// A project is shown by its goal and task; an event by its types and
/// topics; each by the text of its description that's searched.
#[tokio::test]
async fn what_is_said_is_what_is_searched() {
    let pool = database(None).await;
    add_project(
        &pool,
        "macro",
        "MacroBlitz",
        "goal = 'Find water insects', task = 'Photograph them', \
         description = '<p>Turn over a few <b>rock</b>s.</p>'",
    )
    .await;
    // A save stores the text a visitor reads of a description.
    crate::search::document::store_text(
        &pool,
        crate::rewrite::Described::Project,
        "macro",
        "<p>Turn over a few <b>rock</b>s.</p>",
    )
    .await
    .unwrap();
    add_event(
        &pool,
        "walk",
        "Creek Walk",
        3,
        "description = 'Rocks and all.'",
    )
    .await;
    sqlx::raw_sql(
        "INSERT INTO choice_values (list, slug, name, position) VALUES
             ('Topic', 'zorbic', 'Zorbic', 1000);
         INSERT INTO choice_assignments (target, list, value) VALUES
             ('walk', 'Topic', 'zorbic');",
    )
    .execute(&pool)
    .await
    .unwrap();

    let said = said(&pool, &["macro".into(), "walk".into(), "gone".into()])
        .await
        .unwrap();
    check!(said.len() == 2);
    check!(said["macro"].name == "MacroBlitz");
    check!(said["macro"].about == ["Find water insects", "Photograph them"]);
    check!(said["macro"].description == "Turn over a few rocks.");
    check!(said["walk"].about == ["Zorbic"]);
    check!(said["walk"].description == "Rocks and all.");
}

/// Asks the model itself, about some of what "rocks" finds only through
/// descriptions, as orrery's test of the same name does (Dec 18 2026): run
/// it by hand, with Bedrock's keys, which costs a little:
/// `cargo test the_model_leaves_out -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn the_model_leaves_out_what_mentions_the_term_in_passing() {
    let candidates = [
        (
            "MacroBlitz",
            "Document freshwater aquatic macroinvertebrates on iNaturalist; Photograph freshwater macroinvertebrates and upload photos to iNaturalist",
            "Our research question is what macroinvertebrates do you find when you scoop a net in the water or turn over a few rocks?",
        ),
        (
            "River Bug Hunts",
            "Explore the world of aquatic insects and larvae!; Collect & catalog bugs from the bottom of a wadeable stream.",
            "The current should not be too strong to wade, and the rocks should be small enough to pick up and rub off into a plastic dish pan or other small tub.",
        ),
        (
            "Utah Pika Watch",
            "Monitor pika populations in Utah; Visit designated survey and record signs of pika activity",
            "To stay cool, pikas rely on crevices and cavities in rocks for cover and shade.",
        ),
        (
            "Lunar Melt",
            "Map out ancient geologies on the Moon; Map out geological features on lunar images.",
            "When large enough asteroids hit the Moon, the kinetic energy from the impact will carve out a crater and, in many cases, even melt enough rock to send white hot, gooey melt sloshing around the new crater.",
        ),
        (
            "Lunar Melt",
            "Map lunar craters and boulders to study Moon's impact melts; Mark craters and boulders on lunar surface images",
            "These marks help scientists understand the rock fragments in melted flows, their directions, timing, and the Moon's interior structure.",
        ),
        (
            "Ancestors of Mammals in The Karoo, South Africa",
            "Search for and excavate Permian and Devonian fossils in the Karoo; Search and excavation of fossils",
            "The fossils in the Karoo rocks include the ancestors of lizards and snakes, tortoises, and crocodiles and dinosaurs.",
        ),
        (
            "GLOBE Observer: Land Cover",
            "Track land cover state, condition, and changes.; Download the app and help NASA scientists learn about planet Earth.",
            "Land cover describes what you see on the surface of the land such as trees, grass, pavement, or bare rocks or soil.",
        ),
        (
            "Asteroid Occultations",
            "Learn about asteroid characteristics and their orbits; Make observations of asteroid occultations",
            "Asteroids come in all shapes, sizes, and compositions – by studying them more closely, we can learn about such characteristics and refine these space rocks' orbits.",
        ),
    ];
    let shown: Vec<String> = candidates
        .iter()
        .map(|(name, about, excerpt)| format!("{name}\nAbout: {about}\nDescription: {excerpt}"))
        .collect();
    let shown: Vec<&str> = shown.iter().map(String::as_str).collect();

    let asked = question(&shown_terms(&finished("rocks")), &shown);
    let filled =
        crate::llm::form::filled_in_by_bedrock(&FINDER_RELEVANCE, INSTRUCTIONS, &asked, &FORM)
            .await
            .expect("the model should answer");
    println!("{filled}");
    let answer: Answer = serde_json::from_value(filled).expect("the answer fits the form");
    for (at, (name, ..)) in candidates.iter().enumerate() {
        let about = !answer.off_topic.contains(&(at as i64 + 1));
        println!("{}: {name}", if about { "about" } else { "off topic" });
    }
    for off in [1, 2, 3] {
        check!(
            answer.off_topic.contains(&off),
            "{}",
            candidates[off as usize - 1].0
        );
    }
    for about in [4, 5] {
        check!(
            !answer.off_topic.contains(&about),
            "{}",
            candidates[about as usize - 1].0
        );
    }
}
