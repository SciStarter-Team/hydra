//! The project form's tests: what a new project's form asks and checks, what
//! an edit keeps of the project as saved, and that what the form saves reads
//! back as it was given.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use assert2::check;
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    ADD_PATH, DESCRIPTION_ID, Editing, FormShell,
    build::{Managers, Original, Saved, build, record},
    check::check as check_form,
    edit_path,
    values::{Flag, FormValues, Investigator, List, Reference, Related, Resource, Text},
};
use crate::{
    api::fields::{Fixed, Listing},
    audience::{
        form::{AudienceAnswers, AudienceChoices},
        tests::{audience_values, bands, group_values},
    },
    choice::{CheckboxOption, ChoiceCheckboxes, ChoiceLists, ChoiceValue},
    component::{
        detail_page::name::NAME_LIMIT,
        floating_field::{FormError, FormErrors},
        image_field::ImageUrlInput,
        location_picker::RegionEditor,
    },
    project::{ProjectStatus, all::ProjectAll, field::ProjectFieldType},
    rewrite::{Described, RewriteOffer},
    schema::fields::{DONE_ANYWHERE, DONE_AT_AN_ADDRESS, PROJECT, PROMOTE_ANYTIME},
};

/// The choice list `list` picks from.
fn choice_list(list: List) -> crate::choice::ChoiceList {
    match list.listing() {
        Listing::Choice(choices) => choices,
        _ => panic!("{} is a choice list", list.name()),
    }
}

/// The first name a fixed list `list` offers.
fn first_name(list: List) -> String {
    match list.listing() {
        Listing::Vocabulary(vocabulary) => vocabulary.names().next().unwrap().to_string(),
        _ => panic!("{} is a fixed list", list.name()),
    }
}

/// The lists the form picks from: a value or two in each staff keep.
fn lists() -> ChoiceLists {
    ChoiceLists::of(
        [
            ChoiceValue::sample(choice_list(List::Topics), "birds", "Birds", Some(1)),
            ChoiceValue::sample(choice_list(List::Topics), "water", "Water", Some(2)),
            ChoiceValue::sample(choice_list(List::Activities), "hiking", "Hiking", Some(4)),
        ]
        .into_iter()
        .chain(audience_values())
        .chain(group_values()),
    )
}

/// The lists who a project is for is chosen from.
fn audience() -> AudienceChoices {
    AudienceChoices::of(&lists())
}

/// Everything a new project's form requires, filled in, and more besides.
fn filled() -> FormValues {
    let mut values = FormValues::blank(String::new());
    values.name = "Fern Watch".to_string();
    for (text, value) in [
        (Text::Goal, "Count the ferns"),
        (Text::Task, "Photograph ferns"),
        (Text::Description, "Ferns are older than trees."),
        (Text::HowToJoin, "Sign up on our site."),
        (Text::ContactName, "Ada Fern"),
        (Text::ContactEmail, "ada@example.org"),
        (Text::Url, "https://ferns.example.org"),
        (Text::Presenter, "Fern Society"),
        (Text::LocationLanduse, "forests, parks"),
    ] {
        values.texts.insert(text, value.to_string());
    }
    values.flags = BTreeSet::from([Flag::Outdoors, Flag::OnDemand]);
    values.lists = BTreeMap::from([
        (List::Topics, vec!["birds".to_string()]),
        (List::Activities, vec!["hiking".to_string()]),
        (List::Practices, vec![first_name(List::Practices)]),
    ]);
    values.audience = AudienceAnswers::submitted(
        "limited",
        vec!["girl-scouts".to_string()],
        "13",
        Vec::new(),
        "Troop leaders welcome too".to_string(),
    );
    values.image = "https://example.org/fern.jpg".to_string();
    values.location_type = Some(DONE_ANYWHERE);
    values.contact_is_manager = Some(true);
    values.promotion_time = Some(PROMOTE_ANYTIME);
    values.begin = "2026-03-01".to_string();
    values.end = "2026-10-31".to_string();
    values.total_expense = "12.5".to_string();
    values.month_completed = String::new();
    values.year_completed = String::new();
    values.tags = "ferns, forests".to_string();
    values.resources = vec![Resource {
        key: 1,
        name: "Field guide".to_string(),
        url: "https://example.org/guide.pdf".to_string(),
    }];
    values.references = vec![Reference {
        key: 2,
        kind: Some(crate::project::reference::ReferenceType::Blog),
        label: "Ferns in the news".to_string(),
        url: "https://example.org/news".to_string(),
        citation: String::new(),
        detailed_citation: String::new(),
    }];
    values.investigators = vec![Investigator {
        key: 3,
        name: "Dr. Fern".to_string(),
        affiliation: "Fern University".to_string(),
    }];
    values
}

/// `project` as the form edits it, with nothing besides.
fn saved(project: ProjectAll) -> Saved {
    let mut saved = Saved {
        project,
        slug: "fern-watch".to_string(),
        published: true,
        references: Vec::new(),
        investigators: Vec::new(),
        manager_emails: Vec::new(),
        owner: "owner@example.org".to_string(),
        related_names: HashMap::new(),
        address: crate::event::location::SavedAddress::default(),
        values: FormValues::default(),
    };
    saved.values = FormValues::of_saved(&saved, false, &bands());
    saved
}

/// What the form's problems say, in order.
fn messages(errors: &FormErrors) -> Vec<String> {
    errors.iter().map(|error| error.message.clone()).collect()
}

/// The problem told under `field`.
fn problem(errors: &FormErrors, field: &str) -> Option<String> {
    errors.about(field).map(|error| error.message.clone())
}

#[tokio::test]
async fn a_new_project_reads_back_as_it_was_given() {
    let values = filled();
    let user = Ulid::new();
    let built = build(
        &values,
        &Original::New,
        &Managers::Unchanged,
        &lists(),
        user,
        false,
    )
    .await
    .unwrap();
    check!(built.project.page_creator_id == user);
    check!(built.project.status == ProjectStatus::Active);

    let mut saved = saved(built.project.clone());
    saved.references = built.references.clone().unwrap();
    saved.investigators = built.investigators.clone().unwrap();
    let again = FormValues::of_saved(&saved, false, &bands());

    check!(record(&again) == record(&values));
    check!(again.name == values.name);
    // The ages a minimum age stands for are ticked too, for asking them
    // one by one.
    check!(again.audience.reach == values.audience.reach);
    check!(again.audience.ages == bands().from(13));
    check!(
        again.audience.saves(&audience(), &BTreeSet::new())
            == values.audience.saves(&audience(), &BTreeSet::new())
    );
    check!(built.project.specific_audience);
    check!(built.project.audience == bands().from(13).into_iter().collect());
    check!(built.project.limited_to == "Troop leaders welcome too");
    check!(again.image == values.image);
    check!(again.status == values.status);
    check!(again.contact_is_manager == values.contact_is_manager);
    check!(again.references.len() == 1);
    check!(again.references[0].label == "Ferns in the news");
    check!(again.investigators.len() == 1);
    check!(again.investigators[0].affiliation == "Fern University");
    let tags: BTreeSet<&str> = crate::tag::split(&again.tags).collect();
    check!(tags == BTreeSet::from(["ferns", "forests"]));
}

#[test]
fn every_field_the_form_saves_is_one_the_api_takes() {
    for key in record(&filled()).keys() {
        check!(PROJECT.field(key).is_some(), "{key}");
    }
}

#[tokio::test]
async fn an_edit_saves_and_claims_only_what_it_changed() {
    let built = build(
        &filled(),
        &Original::New,
        &Managers::Unchanged,
        &lists(),
        Ulid::new(),
        false,
    )
    .await
    .unwrap();
    let original = Original::Saved(Box::new(saved(built.project)));
    let mut values = original.saved().unwrap().values.clone();
    values
        .texts
        .insert(Text::Goal, "Count every fern".to_string());

    let edit = build(
        &values,
        &original,
        &Managers::Unchanged,
        &lists(),
        Ulid::new(),
        false,
    )
    .await
    .unwrap();

    check!(edit.changed == BTreeSet::from(["goal".to_string()]));
    check!(edit.changed_fields() == [ProjectFieldType::Goal].into_iter().collect());
    check!(edit.references.is_none());
    check!(edit.investigators.is_none());
    let mut expected = original.saved().unwrap().project.clone();
    expected.goal = "Count every fern".to_string();
    check!(edit.project == expected);
}

#[tokio::test]
async fn an_unchanged_edit_changes_nothing() {
    let built = build(
        &filled(),
        &Original::New,
        &Managers::Unchanged,
        &lists(),
        Ulid::new(),
        false,
    )
    .await
    .unwrap();
    let original = Original::Saved(Box::new(saved(built.project)));
    let values = original.saved().unwrap().values.clone();
    let edit = build(
        &values,
        &original,
        &Managers::Unchanged,
        &lists(),
        Ulid::new(),
        false,
    )
    .await
    .unwrap();

    check!(edit.changed.is_empty());
    check!(!edit.changes_project());
}

/// The related-project search is sent the words typed, which picker asks,
/// and what's not to be offered: the project being edited and those
/// picked.
#[test]
fn the_related_search_is_sent_what_it_reads() {
    let picker = super::RelatedPicker {
        list: super::RelatedList::PartOf,
        label: "Part of a larger project",
        help: "",
        picked: Vec::new(),
        single: true,
        not: "01ARZ3NDEKTSV4RRFFQ69G5FAV",
    };
    let html = picker.render_once().unwrap();
    check!(html.contains(r#"<input type="search" name="q" form="""#));
    check!(html.contains("?picker=part_of&amp;not=01ARZ3NDEKTSV4RRFFQ69G5FAV"));
    check!(html.contains(r#"hx-include="previous [data-related-picked]""#));
    check!(html.contains(r#"role="combobox""#));
    let me = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let them = "01BX5ZZKBKACTAV9WEVGEMMVRZ";
    let pairs: Vec<(String, String)> = serde_urlencoded::from_str(&format!(
        "picker=associated_projects&not={me}&associated_projects%5B1%5D%5Bid%5D={them}\
         &associated_projects%5B1%5D%5Bname%5D=Them&associated_projects%5B2%5D%5Bid%5D=Them&q=fern"
    ))
    .unwrap();
    let query = super::RelatedQuery::of(pairs);
    check!(query.q == "fern");
    check!(query.picker == Some(super::RelatedList::AssociatedProjects));
    // Left out by the search itself, so that they don't take up the
    // matches; what isn't an id is ignored.
    check!(query.leave_out == [me.parse::<Ulid>().unwrap(), them.parse().unwrap()]);

    // A new project's picker leaves out only what's picked.
    let pairs: Vec<(String, String)> =
        serde_urlencoded::from_str("picker=part_of&not=&q=fern").unwrap();
    check!(super::RelatedQuery::of(pairs).leave_out.is_empty());
}

/// What a related-project search found is the picker's options, numbered
/// for the arrow keys, and how many is said aloud.
#[test]
fn the_related_search_offers_options_and_says_how_many() {
    let found = |names: &[&str]| {
        super::RelatedResults {
            picker: super::RelatedList::AssociatedProjects,
            found: names
                .iter()
                .map(|name| super::Found {
                    id: format!("id-{name}"),
                    name: name.to_string(),
                })
                .collect(),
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

/// A name sent twice makes a submission unreadable, unless it's a list's
/// (`topics[]`), so each control that's always sent has a name of its own.
#[test]
fn the_form_sends_no_name_twice() {
    let html = shell(
        &Original::New,
        FormValues::blank(String::new()),
        FormErrors::new(),
    )
    .render_once()
    .unwrap();
    let (form, _) = html.split_once("</form>").unwrap();
    let mut sent = BTreeSet::new();
    for tag in form.split('<').filter(|tag| {
        ["input ", "select ", "textarea "]
            .iter()
            .any(|control| tag.starts_with(control))
    }) {
        let has = |attribute: &str| tag.contains(attribute);
        if has(r#"type="radio""#) || has(r#"type="checkbox""#) || has(r#"form="""#) {
            continue;
        }
        let Some((_, name)) = tag.split_once(r#" name=""#) else {
            continue;
        };
        let name = name.split('"').next().unwrap();
        check!(sent.insert(name.to_string()), "sent twice: {}", name);
    }
    check!(sent.contains("name"));
}

#[test]
fn a_submission_is_read_whole() {
    let body = "name=Fern+Watch&goal=Count&task=Look&outdoors=yes&topics%5B%5D=birds\
        &topics%5B%5D=water&contact_is_manager=no&difficulty=2&status=0\
        &location_type=AT&promotion_time=ANYTIME\
        &references%5B4%5D%5Btype%5D=2&references%5B4%5D%5Blabel%5D=Paper\
        &references%5B4%5D%5Burl%5D=https%3A%2F%2Fexample.org\
        &investigators%5B5%5D%5Bname%5D=Ada\
        &resources%5B6%5D%5Bname%5D=Guide&resources%5B6%5D%5Burl%5D=https%3A%2F%2Fexample.org%2Fg\
        &part_of%5Bid%5D=01ARZ3NDEKTSV4RRFFQ69G5FAV&part_of%5Bname%5D=Big\
        &associated_projects%5B1%5D%5Bid%5D=01BX5ZZKBKACTAV9WEVGEMMVRZ&associated_projects%5B1%5D%5Bname%5D=Other\
        &related_q=ignored";
    let values = FormValues::submitted(body).unwrap();

    check!(values.name == "Fern Watch");
    check!(values.text(Text::Goal) == "Count");
    check!(values.flag(Flag::Outdoors));
    check!(!values.flag(Flag::Indoors));
    check!(values.list(List::Topics) == ["birds", "water"]);
    check!(values.contact_is_manager == Some(false));
    check!(values.difficulty == Some(Fixed::Code(2)));
    check!(values.status == Some(Fixed::Code(0)));
    check!(values.location_type == Some(DONE_AT_AN_ADDRESS));
    check!(values.promotion_time == Some(PROMOTE_ANYTIME));
    check!(values.references.len() == 1);
    check!(values.references[0].key == 4);
    check!(values.references[0].label == "Paper");
    check!(values.investigators[0].name == "Ada");
    check!(values.resources[0].url == "https://example.org/g");
    check!(
        values.part_of
            == Some(Related {
                id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
                name: "Big".to_string()
            })
    );
    check!(values.associated_projects.len() == 1);
    check!(values.next_key() == 7);
}

#[test]
fn a_new_project_is_asked_what_orrery_asks() {
    let values = FormValues::blank(String::new());
    let errors = check_form(&values, &Original::New, &Managers::Unchanged, &audience());
    let told = messages(&errors);
    for message in [
        "Enter a name for your project.",
        "Choose where the project can be done.",
        "Add a cover image for your project.",
        "Add a description of your project.",
        "Explain how to get started.",
        "Choose at least one topic.",
        "Enter the contact person's name.",
        "Enter the contact person's email address.",
        "Choose whether the contact person is also the project manager.",
    ] {
        check!(told.iter().any(|told| told == message), "{message}");
    }
    // Told in the order the form asks them.
    let at = |message: &str| told.iter().position(|told| told == message).unwrap();
    check!(at("Enter a name for your project.") < at("Choose where the project can be done."));
    check!(at("Choose where the project can be done.") < at("Add a cover image for your project."));
    check!(at("Add a cover image for your project.") < at("Add a description of your project."));
    check!(at("Add a description of your project.") < at("Explain how to get started."));
    check!(at("Explain how to get started.") < at("Choose at least one topic."));
    check!(at("Choose at least one topic.") < at("Enter the contact person's name."));
    // All of them are fields left unfilled, which hold the submit button.
    check!(errors.missing() == errors.len());
    check!(problem(&errors, ImageUrlInput::NAME).is_some());
    check!(problem(&errors, "goal").is_some());
    check!(problem(&errors, "task").is_some());

    check!(check_form(&filled(), &Original::New, &Managers::Unchanged, &audience()).is_empty());
}

#[test]
fn an_edit_is_checked_only_where_it_changes() {
    // An older project, saved without an image, a contact or an audience.
    let project = ProjectAll {
        project_id: Ulid::new(),
        name: "Old Ferns".to_string(),
        goal: "x".repeat(200),
        ..ProjectAll::default()
    };
    let original = Original::Saved(Box::new(saved(project)));
    let mut values = original.saved().unwrap().values.clone();
    check!(check_form(&values, &original, &Managers::Unchanged, &audience()).is_empty());

    values.texts.insert(Text::Url, "ferns".to_string());
    let errors = check_form(&values, &original, &Managers::Unchanged, &audience());
    check!(messages(&errors) == ["Enter the whole link, starting with https:// or http://."]);
}

#[test]
fn a_name_is_held_to_the_limit_unless_kept_as_saved() {
    let longer = "é".repeat(NAME_LIMIT + 1);
    let mut values = filled();
    values.name = "é".repeat(NAME_LIMIT);
    check!(check_form(&values, &Original::New, &Managers::Unchanged, &audience()).is_empty());
    values.name = longer.clone();
    let errors = check_form(&values, &Original::New, &Managers::Unchanged, &audience());
    check!(messages(&errors) == ["Shorten the name to 80 characters or fewer."]);

    // A project saved with a longer name keeps it through an edit, but not
    // a change to it.
    let project = ProjectAll {
        project_id: Ulid::new(),
        name: longer.clone(),
        ..ProjectAll::default()
    };
    let original = Original::Saved(Box::new(saved(project)));
    let mut values = original.saved().unwrap().values.clone();
    check!(check_form(&values, &original, &Managers::Unchanged, &audience()).is_empty());
    values.name = format!("{longer}!");
    let errors = check_form(&values, &original, &Managers::Unchanged, &audience());
    check!(messages(&errors) == ["Shorten the name to 80 characters or fewer."]);
}

#[test]
fn links_addresses_dates_and_numbers_are_checked_as_such() {
    let mut values = filled();
    values
        .texts
        .insert(Text::NotificationEmail, "ada@".to_string());
    values.texts.insert(Text::DataUrl, "data".to_string());
    values.begin = "2026-10-31".to_string();
    values.end = "2026-03-01".to_string();
    values.month_completed = "13".to_string();
    values.year_completed = "26".to_string();
    values.total_expense = "a lot".to_string();
    let errors = check_form(&values, &Original::New, &Managers::Unchanged, &audience());

    check!(
        problem(&errors, "notification_email").as_deref()
            == Some("Enter a whole email address, such as name@example.org.")
    );
    check!(
        problem(&errors, "data_publication_url").as_deref()
            == Some("Enter the whole link, starting with https:// or http://.")
    );
    check!(problem(&errors, "end").as_deref() == Some("The project can't end before it begins."));
    check!(problem(&errors, "begin").as_deref() == Some("The project can't end before it begins."));
    check!(problem(&errors, "month_completed").as_deref() == Some("Choose a month."));
    check!(problem(&errors, "year_completed").as_deref() == Some("Choose a year."));
    check!(problem(&errors, "total_expense").as_deref() == Some("Enter an amount, such as 12.50."));
}

#[test]
fn an_address_and_rows_are_checked_where_they_are_given() {
    let mut values = filled();
    values.location_type = Some(DONE_AT_AN_ADDRESS);
    values.resources.push(Resource {
        key: 9,
        name: "Field guide".to_string(),
        url: String::new(),
    });
    values.references[0].label = String::new();
    values.investigators[0].name = String::new();
    let errors = check_form(&values, &Original::New, &Managers::Unchanged, &audience());

    check!(
        problem(&errors, "address").as_deref()
            == Some("Enter the address or city where the project takes place.")
    );
    check!(
        problem(&errors, "resources[9][name]").as_deref()
            == Some("Another resource has this name. Give each its own.")
    );
    check!(
        problem(&errors, "resources[9][url]").as_deref()
            == Some("Upload this resource, or enter its link.")
    );
    check!(
        problem(&errors, "references[2][label]").as_deref()
            == Some("Enter the publication's title.")
    );
    check!(
        problem(&errors, "investigators[3][name]").as_deref()
            == Some("Enter the investigator's name.")
    );
}

#[test]
fn a_manager_without_an_account_is_refused_only_when_typed() {
    let mut values = filled();
    values.managers = "nobody@example.org".to_string();
    let refused =
        Managers::Refused("No SciStarter account has the address nobody@example.org.".to_string());
    let errors = check_form(&values, &Original::New, &refused, &audience());
    check!(
        problem(&errors, "managers").as_deref()
            == Some("No SciStarter account has the address nobody@example.org.")
    );
}

/// The form showing `values` for `original`, without loading the lists.
fn shell(original: &Original, values: FormValues, errors: FormErrors) -> FormShell {
    let mut lists = BTreeMap::new();
    for list in List::ALL {
        let options: Vec<CheckboxOption> = match list.listing() {
            Listing::Vocabulary(vocabulary) => super::vocabulary_options(*list, vocabulary),
            _ => Vec::new(),
        };
        let picked = values.list(*list).iter().cloned().collect();
        lists.insert(
            *list,
            ChoiceCheckboxes::of_options(list.name(), options, picked, None)
                .with_legend(list.name())
                .errors(&errors),
        );
    }
    let (editing, action) = match original.saved() {
        Some(saved) => (
            Some(Editing {
                project_id: saved.project.project_id,
                name: saved.project.name.clone(),
                slug: saved.slug.clone(),
                owner: saved.owner.clone(),
            }),
            edit_path(&saved.slug),
        ),
        None => (None, ADD_PATH.to_string()),
    };
    FormShell {
        editing,
        image: super::cover_image(&values, &errors),
        tags: super::tag_input(&values),
        region: RegionEditor::new(
            "regions",
            "project-regions",
            values.regions.clone(),
            super::AREA_HELP,
        )
        .errors(&errors),
        errors,
        values,
        exchange: None,
        publishes: false,
        lists,
        audience: audience(),
        saved_audience: original.saved().map(|saved| saved.values.audience.clone()),
        just_saved: false,
        restored: false,
        rewrite: RewriteOffer::new(Described::Project, DESCRIPTION_ID),
        action,
    }
}

#[test]
fn a_new_projects_form_is_the_add_form() {
    let html = shell(&Original::New, filled(), FormErrors::new())
        .render_once()
        .unwrap();

    check!(html.contains("Add Your Project"));
    check!(html.contains(r#"data-check="/add/project/check""#));
    check!(html.contains("data-detail-form data-project-form"));
    check!(!html.contains("data-editing"));
    check!(html.contains("Submit project for review"));
    check!(html.contains("Cataloging Guidelines"));
    check!(html.contains("<span>Project details</span></h2>"));
    check!(!html.contains("(optional)"));
    check!(html.contains(r#"data-rewrite="project-description""#));
    check!(html.contains(r#"id="project-description""#));
    check!(html.contains("As the one adding it, you may always edit it."));
    // The saved rows keep their keys; the blank rows the script copies are
    // the page's, not the form's.
    check!(html.contains(r#"name="references[2][label]""#));
    check!(!html.contains("<template"));
    check!(html.contains(r#"value="ANY" checked"#));
    check!(html.contains(r#"data-when="near""#));
    check!(html.contains(r#"data-related="part_of" data-single"#));
}

/// "On demand" and "In person" aren't offered, but a project that said
/// either keeps it through an edit.
#[test]
fn a_retired_way_of_taking_part_is_kept_but_not_offered() {
    let html = shell(&Original::New, filled(), FormErrors::new())
        .render_once()
        .unwrap();
    check!(html.contains(r#"<input type="hidden" name="on_demand" value="yes">"#));
    check!(!html.contains(r#"type="checkbox" name="on_demand""#));
    check!(!html.contains("name=\"in_person\""));
    check!(html.contains(r#"type="checkbox" name="outdoors" value="yes" checked"#));
    check!(html.contains("How long each time"));
}

#[test]
fn what_participants_did_is_kept_but_not_asked() {
    let mut values = filled();
    values.lists.insert(
        List::ParticipationTasks,
        vec!["Joined the project".into(), "Data collection".into()],
    );
    let html = shell(&Original::New, values, FormErrors::new())
        .render_once()
        .unwrap();
    check!(html.contains(r#"value="Data collection" checked"#));
    check!(html.contains(r#"value="Classification / Transcription""#));
    check!(!html.contains(r#"type="checkbox" name="participation_tasks[]" value="Participated""#));
    check!(
        !html
            .contains(r#"type="checkbox" name="participation_tasks[]" value="Joined the project""#)
    );
    check!(html.contains(
        r#"<input type="hidden" name="participation_tasks[]" value="Joined the project">"#
    ));
}

#[test]
fn each_section_heading_leads_with_its_icon() {
    let html = shell(&Original::New, filled(), FormErrors::new())
        .render_once()
        .unwrap();
    check!(html.matches(r#"<h2 id="add-section-"#).count() == 12);
    check!(
        html.matches(r#"class="add-section-title"><svg class="line-icon add-section-icon""#)
            .count()
            == 12
    );
    // In the event form's order: when and where, what it is, who can take
    // part, its links, then what it costs, as an event's admission.
    let at = |text: &str| html.find(text).unwrap();
    let order = [
        "<span>When and where</span>",
        "<span>Project details</span>",
        ">Who can participate?<span",
        "<span>Project links &amp; sign-up</span>",
        "<span>Total cost to the participant</span>",
        "<span>Taking part</span>",
        "<span>What participants need</span>",
        "<span>Help people discover your project</span>",
        "<span>Related projects</span>",
        "<span>Contact information</span>",
        "<span>Promoting your project</span>",
        "<span>Reputation and research</span>",
    ];
    for pair in order.windows(2) {
        check!(at(pair[0]) < at(pair[1]), "{} before {}", pair[0], pair[1]);
    }
    // Within them, as orrery's form asks.
    check!(at(r#"name="begin""#) < at(r#"name="location_type""#));
    check!(at("Project cover image") < at(r#"name="goal""#));
    check!(at(r#"name="url""#) < at(r#"name="signup_url""#));
    check!(at(r#"name="topics[]""#) < at(r#"name="tags""#));
    check!(html.contains("What ages is this project suitable for?"));
    check!(html.contains(r#"<fieldset class="choice-group" data-when="complete">"#));
    check!(html.contains(r#"<option value="4""#));
}

#[test]
fn fixed_lists_are_offered_by_name_unless_their_order_means_something() {
    let labels = |list: List| match list.listing() {
        Listing::Vocabulary(vocabulary) => super::vocabulary_options(list, vocabulary)
            .into_iter()
            .map(|option| option.label)
            .collect::<Vec<_>>(),
        _ => panic!("{} is a fixed list", list.name()),
    };

    let practices = labels(List::Practices);
    check!(practices.first().map(String::as_str) == Some("Analyzing and interpreting data"));
    check!(
        practices.last().map(String::as_str)
            == Some("Using mathematics and computational thinking")
    );
    // The catch-all comes last.
    let sponsors = labels(List::Sponsors);
    check!(sponsors.last().map(String::as_str) == Some("Other/none"));
    check!(sponsors.first().map(String::as_str) != Some("Other/none"));
    // Consent, from least to most, as stored.
    check!(
        labels(List::DataConsent)
            == [
                "Not at all",
                "Through a generic terms of use agreement",
                "Through signature of an informed consent form",
                "Other",
            ]
    );
}

#[test]
fn the_completion_year_is_picked_latest_first() {
    let this_year = jiff::Zoned::now().year().to_string();
    let years = FormShell::completion_years("");
    check!(years.first() == Some(&this_year));
    check!(years.last().map(String::as_str) == Some("1900"));
    check!(years.windows(2).all(|pair| pair[0] > pair[1]));

    // A year saved outside the range is offered where it falls, so an edit
    // keeps it.
    let years = FormShell::completion_years("2101");
    check!(years.first().map(String::as_str) == Some("2101"));
    check!(years.len() == FormShell::completion_years("").len() + 1);
    check!(FormShell::completion_years("1999").len() == FormShell::completion_years("").len());

    let mut values = filled();
    values.status = Some(Fixed::Code(4));
    values.year_completed = "1999".to_string();
    let html = shell(&Original::New, values, FormErrors::new())
        .render_once()
        .unwrap();
    check!(html.contains(r#"<select name="year_completed">"#));
    check!(html.contains(r#"<option value="1999" selected>1999</option>"#));
}

#[test]
fn a_saved_blog_is_kept_though_no_longer_asked() {
    let project = ProjectAll {
        project_id: Ulid::new(),
        name: "Fern Watch".to_string(),
        blog_url: "https://ferns.example.org/blog".to_string(),
        ..ProjectAll::default()
    };
    let original = Original::Saved(Box::new(saved(project)));
    let values = original.saved().unwrap().values.clone();
    let html = shell(&original, values, FormErrors::new())
        .render_once()
        .unwrap();
    check!(html.contains(
        r#"<input type="hidden" name="blog_url" value="https://ferns.example.org/blog">"#
    ));
    check!(!html.contains("Project blog"));

    let html = shell(&Original::New, filled(), FormErrors::new())
        .render_once()
        .unwrap();
    check!(!html.contains(r#"name="blog_url""#));
}

#[test]
fn an_edits_form_goes_back_to_the_project_and_names_its_owner() {
    let project = ProjectAll {
        project_id: Ulid::new(),
        name: "Fern Watch".to_string(),
        part_of: Some(Ulid::new()),
        ..ProjectAll::default()
    };
    let original = Original::Saved(Box::new(saved(project)));
    let values = original.saved().unwrap().values.clone();
    let html = shell(&original, values, FormErrors::new())
        .render_once()
        .unwrap();

    // The frame of the editor pages titles an edit, so the form doesn't.
    check!(!html.contains("Edit Fern Watch"));
    check!(!html.contains("add-form-title"));
    check!(html.contains(r#"data-check="/projects/fern-watch/edit/check""#));
    check!(html.contains(" data-editing"));
    check!(html.contains(r#"href="/projects/fern-watch" data-discard>Back to the project</a>"#));
    check!(html.contains("The project's owner, owner@example.org, may always edit it."));
    check!(!html.contains(r#"name="exchange""#));
    check!(html.contains(r#"name="part_of[id]""#));
}

#[test]
fn a_refused_form_marks_what_it_was_refused_over() {
    let errors = FormErrors::from(FormError::at("name", "Enter the name."));
    let html = shell(&Original::New, FormValues::blank(String::new()), errors)
        .render_once()
        .unwrap();

    // Told under the field, and counted above the submit button.
    check!(html.contains(
        r#"<p id="name-problem" class="field-problem" data-for="name">Enter the name.</p>"#
    ));
    check!(html.contains(r#"aria-invalid="true""#));
    check!(html.contains(">Fix the field marked in red above, then submit again.</p>"));
    check!(!html.contains("form-error"));
}

#[test]
fn the_rows_the_script_copies_are_keyed_zero() {
    let html = super::RowTemplates.render_once().unwrap();

    check!(html.contains(r#"<template id="project-row-references">"#));
    check!(html.contains(r#"name="references[0][label]""#));
    check!(html.contains(r#"name="investigators[0][name]""#));
    check!(html.contains(r#"name="resources[0][url]""#));
    check!(html.contains(r#"<template id="project-related-item">"#));
}

/// Every field the form refuses tells its problem under it, once, in the
/// element that describes its controls, and the submit button counts it.
#[test]
fn every_problem_is_told_under_its_field() {
    let controls = [
        "name",
        ImageUrlInput::NAME,
        "location_type",
        "regions",
        "begin",
        "end",
        "month_completed",
        "year_completed",
        "total_expense",
        "contact_is_manager",
        "managers",
        "promotion_target",
    ]
    .into_iter()
    // The blog is kept, not asked for, so nothing is told of it.
    .chain(
        Text::ALL
            .iter()
            .filter(|text| **text != Text::BlogUrl)
            .map(|text| text.name()),
    )
    .chain(List::ALL.iter().map(|list| list.name()));
    let mut missing = Vec::new();
    for control in controls {
        let html = shell(
            &Original::New,
            FormValues::blank(String::new()),
            FormErrors::from(FormError::at(control, "Fix this.")),
        )
        .render_once()
        .unwrap();
        let told = format!(
            r#"<p id="{control}-problem" class="field-problem" data-for="{control}">Fix this.</p>"#
        );
        if html.matches(&told).count() != 1 {
            missing.push((control, html.matches(&told).count()));
        }
        check!(html.contains(">Fix the field marked in red above, then submit again.</p>"));
    }
    check!(missing == Vec::<(&str, usize)>::new());
}

/// What a project at one place must give, as an event at one place must: a
/// street address or a city, told under the place search.
#[test]
fn a_project_at_one_place_gives_its_address_or_city() {
    let mut values = filled();
    values.location_type = Some(DONE_AT_AN_ADDRESS);
    let told = |values: &FormValues| {
        problem(
            &check_form(values, &Original::New, &Managers::Unchanged, &audience()),
            "address",
        )
    };

    values
        .texts
        .insert(Text::LocationName, "Fern Hall".to_string());
    check!(told(&values).as_deref() == Some("Add the venue\u{2019}s city or street address."));

    values.texts.remove(&Text::LocationName);
    values.place_query = "Fern Ha".to_string();
    check!(
        told(&values).as_deref()
            == Some("Choose a place from the list, or use what you typed as the venue name.")
    );

    values.texts.insert(Text::City, "Springfield".to_string());
    check!(told(&values) == None);
}

/// A project at one place is pinned at the place picked for it, as an event
/// is, and one typed by hand is looked up once it's saved; a project at
/// no one place keeps whatever point it has.
#[tokio::test]
async fn a_project_is_pinned_where_its_place_was_picked() {
    let made = async |values: &FormValues, original: &Original| {
        build(
            values,
            original,
            &Managers::Unchanged,
            &lists(),
            Ulid::new(),
            false,
        )
        .await
        .unwrap()
    };
    let mut values = filled();
    values.location_type = Some(DONE_AT_AN_ADDRESS);
    values.texts.insert(Text::City, "Springfield".to_string());
    values.latitude = "39.8".to_string();
    values.longitude = "-89.65".to_string();

    let picked = made(&values, &Original::New).await;
    check!(picked.project.point == crate::event::location::picked_point("39.8", "-89.65"));
    check!(!picked.moves_address());

    let mut typed = values.clone();
    typed.latitude.clear();
    typed.longitude.clear();
    let typed = made(&typed, &Original::New).await;
    check!(typed.project.point == None);
    check!(typed.moves_address());

    let mut anywhere = values.clone();
    anywhere.location_type = Some(DONE_ANYWHERE);
    check!(made(&anywhere, &Original::New).await.project.point == None);

    // Edited, the place is given back where it was saved pinned: kept as
    // it is, until the address is typed over.
    let mut saved = saved(picked.project);
    saved.address = crate::event::location::SavedAddress {
        parts: [
            String::new(),
            "Springfield".to_string(),
            String::new(),
            String::new(),
            String::new(),
        ],
        coordinates: Some((39.8, -89.65)),
    };
    saved.values = FormValues::of_saved(&saved, false, &bands());
    check!(saved.values.latitude == "39.8");
    let original = Original::Saved(Box::new(saved));
    let unchanged = made(&original.saved().unwrap().values, &original).await;
    check!(unchanged.changed.is_empty());

    let mut moved = original.saved().unwrap().values.clone();
    moved.texts.insert(Text::City, "Shelbyville".to_string());
    let moved = made(&moved, &original).await;
    check!(!moved.changed.contains("point"));
    check!(moved.moves_address());
}

/// Where a project is done is asked in the event form's words and order,
/// and a project at one place is found with the event form's place search,
/// its other details asked under it.
#[test]
fn where_a_project_is_done_is_asked_as_an_events_place_is() {
    let mut values = filled();
    values.location_type = Some(DONE_AT_AN_ADDRESS);
    values
        .texts
        .insert(Text::LocationName, "Fern Hall".to_string());
    values.latitude = "39.8".to_string();
    let html = shell(&Original::New, values, FormErrors::new())
        .render_once()
        .unwrap();
    let at = |text: &str| html.find(text).unwrap();

    check!(at(r#"value="AT" checked"#) < at(r#"value="NEAR""#));
    check!(at(r#"value="NEAR""#) < at(r#"value="ANY""#));
    check!(html.contains(
        r#"<span>At one place<span class="radio-option-note">A venue, park, or other address people come to</span></span>"#
    ));
    check!(
        html.contains(r#"<span class="pill-label">Project location<span class="pill-required""#)
    );
    check!(html.contains("data-place-picker"));
    check!(html.contains(r#"Powered by <a href="https://www.geoapify.com/""#));
    check!(html.contains(r#"<input type="hidden" name="latitude" value="39.8">"#));
    check!(html.contains(r#"value="Fern Hall""#));
    check!(at("Venue &amp; address details") < at("Other location details"));
    check!(html.contains(
        r#"<p id="regions-help" class="field-help">Mark the area on the map, or find it by name.</p>"#
    ));
}

/// Social media accounts are saved in one form whichever way they were
/// typed; one that can't be read is refused once it's changed, and kept as
/// it was saved until then, as orrery's form does.
#[tokio::test]
async fn social_accounts_are_saved_as_handles_or_addresses_and_old_ones_kept() {
    let mut values = filled();
    values
        .texts
        .insert(Text::InstagramPage, "@scistarter".to_string());
    values
        .texts
        .insert(Text::TwitterName, "twitter.com/SciStarter".to_string());
    values.texts.insert(
        Text::LinkedinPage,
        "linkedin.com/company/scistarter".to_string(),
    );
    let built = build(
        &values,
        &Original::New,
        &Managers::Unchanged,
        &lists(),
        Ulid::new(),
        false,
    )
    .await
    .unwrap();
    check!(built.project.instagram_page == "https://www.instagram.com/scistarter/");
    check!(built.project.twitter_name == "SciStarter");
    check!(built.project.linkedin_page == "https://linkedin.com/company/scistarter");

    let project = ProjectAll {
        project_id: Ulid::new(),
        name: "Old Ferns".to_string(),
        twitter_name: "an old name with spaces".to_string(),
        ..ProjectAll::default()
    };
    let original = Original::Saved(Box::new(saved(project)));
    let mut values = original.saved().unwrap().values.clone();
    check!(check_form(&values, &original, &Managers::Unchanged, &audience()).is_empty());
    values
        .texts
        .insert(Text::TwitterName, "@also not a name".to_string());
    let errors = check_form(&values, &original, &Managers::Unchanged, &audience());
    check!(
        problem(&errors, "twitter_name").as_deref()
            == Some("Enter the name on X, such as @yourname, or the profile's address.")
    );
}
