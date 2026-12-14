use assert2::check;
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::*;

const NEWER: &str = "01BX5ZZKBKACTAV9WEVGEMMVRZ";
const OLDER: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV";

fn listed(id: &str, name: &str, path: &str) -> Listed {
    Listed {
        id: id.to_string(),
        name: name.to_string(),
        path: path.to_string(),
    }
}

/// Newest first, as [`SameName::of`] reads them.
fn bioblitzes() -> Vec<Listed> {
    vec![
        listed(NEWER, "City BioBlitz", "/events/city-bioblitz-2026"),
        listed(
            "01C0000000000000000000000A",
            "Pond Watch",
            "/events/pond-watch",
        ),
        listed(OLDER, " city bioblitz ", "/events/city-bioblitz"),
    ]
}

#[test]
fn nothing_named_so_says_nothing() {
    let same = SameName::among(Described::Event, "River Count", None, bioblitzes());
    check!(same == SameName::none(Described::Event));
    check!(same.render_once().unwrap() == "");

    // Nor does a name not yet typed.
    let same = SameName::among(Described::Event, "  ", None, bioblitzes());
    check!(same.count == 0);
}

#[test]
fn an_event_named_so_is_linked_in_a_new_tab() {
    let only = vec![listed(NEWER, "City BioBlitz", "/events/city-bioblitz")];
    let same = SameName::among(Described::Event, "city bioblitz", None, only);
    check!(same.count == 1);
    let html = same.render_once().unwrap();
    check!(
        html == "<p class=\"name-note\">An event called “<a href=\"/events/city-bioblitz\" \
                 target=\"_blank\" rel=\"noopener\">City BioBlitz<span class=\"sr-only\"> \
                 (opens in a new tab)</span></a>” is already on SciStarter. If it’s yours, \
                 you can edit it instead. If not, adding the place or date to your event’s \
                 name helps people tell them apart.</p>"
    );
}

#[test]
fn several_are_counted_and_the_newest_linked() {
    let same = SameName::among(Described::Event, "CITY BIOBLITZ", None, bioblitzes());
    check!(same.count == 2);
    check!(same.newest.as_ref().map(|newest| newest.id.as_str()) == Some(NEWER));
    let html = same.render_once().unwrap();
    check!(html.starts_with(
        "<p class=\"name-note\">2 events called “<a href=\"/events/city-bioblitz-2026\""
    ));
    check!(html.contains(
        "” are already on SciStarter. If one of them is yours, you can edit it instead."
    ));
}

#[test]
fn the_one_being_edited_does_not_match_itself() {
    let newer: Ulid = NEWER.parse().unwrap();
    let same = SameName::among(Described::Event, "City BioBlitz", Some(newer), bioblitzes());
    check!(same.count == 1);
    check!(same.newest.map(|newest| newest.path) == Some("/events/city-bioblitz".to_string()));
}

#[test]
fn a_project_named_so_is_told_in_a_projects_words() {
    let only = vec![listed(NEWER, "Stream Team", "/projects/stream-team")];
    let html = SameName::among(Described::Project, "Stream Team", None, only)
        .render_once()
        .unwrap();
    check!(html.starts_with("<p class=\"name-note\">A project called “"));
    check!(html.ends_with(
        "If it’s yours, you can edit it instead. If not, a name that sets yours apart helps \
         people find it.</p>"
    ));
}

/// The form's holder asks again as the name is typed, leaving out the one
/// edited, and the name field is described by it.
#[test]
fn the_holder_asks_as_the_name_is_typed() {
    let html = SameNameHolder {
        same: SameName::none(Described::Project),
        except: Some(OLDER.parse().unwrap()),
    }
    .render_once()
    .unwrap();
    check!(html.contains(&format!(
        r##"<div id="project-name-same" class="name-same" aria-live="polite" hx-get="/add/same-name?kind=project&amp;except={OLDER}" hx-include="#project-name" hx-trigger="input changed delay:500ms from:#project-name" hx-swap="innerMorph"></div>"##
    )));
    check!(SameNameHolder::id(Described::Project) == "project-name-same");
}
