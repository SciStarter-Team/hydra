use std::collections::BTreeMap;

use assert2::check;
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::*;

const ME: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
const THEM: &str = "01BX5ZZKBKACTAV9WEVGEMMVRZ";

/// A picker's search is sent what it finds, the words typed, which picker
/// asks, and what's not to be offered: the one being edited and those
/// picked.
#[test]
fn the_search_is_sent_what_it_reads() {
    let errors = FormErrors::new();
    let picker = RelatedPicker {
        list: RelatedList::PartOf,
        finds: Finds::Events,
        label: "Part of a larger event",
        help: "",
        picked: Vec::new(),
        not: ME,
        errors: &errors,
    };
    let html = picker.render_once().unwrap();
    check!(html.contains(r#"<input type="search" name="q" form="""#));
    check!(html.contains(&format!(
        "/add/related?kind=event&amp;picker=part_of&amp;not={ME}"
    )));
    check!(html.contains(r#"hx-include="previous [data-related-picked]""#));
    check!(html.contains(r#"role="combobox""#));
    check!(html.contains(r#"data-related="part_of" data-single data-problem-holder"#));
    // The blank pick the script copies, which isn't submitted.
    let (_, blank) = html.split_once("<template data-related-template>").unwrap();
    check!(
        blank
            .trim_start()
            .starts_with(r#"<li class="related-item" data-related-item>"#)
    );
    check!(blank.contains(r#"<input type="hidden" name="[id]" value="" data-related-id>"#));

    let pairs: Vec<(String, String)> = serde_urlencoded::from_str(&format!(
        "kind=project&picker=associated_projects&not={ME}&associated_projects%5B1%5D%5Bid%5D={THEM}\
         &associated_projects%5B1%5D%5Bname%5D=Them&associated_projects%5B2%5D%5Bid%5D=Them&q=fern"
    ))
    .unwrap();
    let query = RelatedQuery::of(pairs);
    check!(query.q == "fern");
    check!(query.picker == Some(RelatedList::AssociatedProjects));
    check!(query.finds == Some(Finds::Projects));
    check!(query.not == Some(ME.parse::<Ulid>().unwrap()));
    // Left out by the search itself, so that they don't take up the
    // matches; what isn't an id is ignored.
    check!(query.leave_out == [THEM.parse::<Ulid>().unwrap(), ME.parse().unwrap()]);

    // A new one's picker leaves out only what's picked.
    let pairs: Vec<(String, String)> =
        serde_urlencoded::from_str("kind=event&picker=part_of&not=&q=fern").unwrap();
    let query = RelatedQuery::of(pairs);
    check!(query.leave_out.is_empty());
    check!(query.finds == Some(Finds::Events));
    check!(query.picker == Some(RelatedList::PartOf));
}

/// What a search found is the picker's options, numbered for the arrow
/// keys, and how many is said aloud.
#[test]
fn the_search_offers_options_and_says_how_many() {
    let found = |names: &[&str]| {
        RelatedResults {
            picker: RelatedList::AssociatedProjects,
            finds: Finds::Projects,
            found: Some(
                names
                    .iter()
                    .map(|name| Found {
                        id: format!("id-{name}"),
                        name: name.to_string(),
                        when: None,
                        unpublished: false,
                    })
                    .collect(),
            ),
        }
        .render_once()
        .unwrap()
    };
    let html = found(&[]);
    check!(html.contains(
        r#"<span id="associated_projects-status" hx-swap-oob="innerHTML">Nothing found</span>"#
    ));
    check!(!html.contains("<li"));
    check!(found(&["Fern"]).contains(">1 found<"));
    let html = found(&["Fern", "Moss"]);
    check!(html.contains(">2 found<"));
    check!(html.contains(
        r#"<li id="associated_projects-results-1" role="option" aria-selected="false" data-id="id-Moss" data-name="Moss"><span class="place-name">Moss</span></li>"#
    ));
}

/// A search that finds nothing says so where its options would be, as well
/// as aloud; one that finds something, or nothing searched for, hides the
/// line again.
#[test]
fn a_search_finding_nothing_says_so_where_the_options_would_be() {
    let reply = |found: Option<Vec<Found>>| {
        RelatedResults {
            picker: RelatedList::PartOf,
            finds: Finds::Events,
            found,
        }
        .render_once()
        .unwrap()
    };
    let line = |hidden: &str| {
        format!(
            r#"<p id="part_of-nothing" class="place-search-results related-nothing" hx-swap-oob="true" data-combobox-nothing{hidden}>No matching events found. Try another search.</p>"#
        )
    };

    check!(reply(Some(Vec::new())).contains(&line("")));
    let found = reply(Some(vec![Found {
        id: THEM.to_string(),
        name: "Snow Week".to_string(),
        when: None,
        unpublished: false,
    }]));
    check!(found.contains(&line(" hidden")));
    let cleared = reply(None);
    check!(cleared.contains(&line(" hidden")));
    check!(cleared.contains(r#"<span id="part_of-status" hx-swap-oob="innerHTML"></span>"#));
}

/// An event found says when it is, and whether it's still waiting to be
/// published, which tells same-named ones apart.
#[test]
fn an_event_found_says_when_it_is_and_whether_its_published() {
    let event = |when: Option<&str>, unpublished| {
        RelatedResults {
            picker: RelatedList::PartOf,
            finds: Finds::Events,
            found: Some(vec![Found {
                id: THEM.to_string(),
                name: "Snow Week".to_string(),
                when: when.map(str::to_string),
                unpublished,
            }]),
        }
        .render_once()
        .unwrap()
    };
    let when = r#"<time datetime="2026-12-15T17:00:00Z">Dec 15, 2026</time>"#;
    check!(event(Some(when), true).contains(&format!(
        r#"<span class="place-name">Snow Week</span><span class="place-context">{when} · Not yet published</span></li>"#
    )));
    check!(event(Some(when), false).contains(&format!(
        r#"<span class="place-context">{when}</span></li>"#
    )));
    check!(event(None, true).contains(r#"<span class="place-context">Not yet published</span>"#));
    check!(!event(None, false).contains("place-context"));
}

/// The links picked are read in the order of their keys, the order they
/// were picked in; one without an id is none.
#[test]
fn the_links_picked_are_read_in_their_order() {
    let link = |id: &str, name: &str| RelatedSubmission {
        id: id.to_string(),
        name: name.to_string(),
    };
    let list = BTreeMap::from([
        (2, link(ME, "Second")),
        (1, link(&format!(" {THEM} "), "First")),
        (3, link("", "None")),
    ]);
    check!(
        RelatedSubmission::read_list(&list)
            == [
                Related {
                    id: THEM.to_string(),
                    name: "First".to_string(),
                },
                Related {
                    id: ME.to_string(),
                    name: "Second".to_string(),
                },
            ]
    );
    check!(RelatedList::Projects.prefix(0) == "projects[1]");
    check!(RelatedList::PartOf.prefix(3) == "part_of");
}
