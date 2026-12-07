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
    add::TagInput,
    api::fields::{Fixed, Listing},
    choice::{CheckboxOption, ChoiceCheckboxes, ChoiceLists, ChoiceValue},
    component::{
        detail_page::name::NAME_LIMIT,
        floating_field::{FormError, FormErrors},
        image_field::{ImageField, ImageLayout, ImageUrlInput},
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
    ChoiceLists::of([
        ChoiceValue::sample(choice_list(List::Topics), "birds", "Birds", Some(1)),
        ChoiceValue::sample(choice_list(List::Topics), "water", "Water", Some(2)),
        ChoiceValue::sample(choice_list(List::Audience), "families", "Families", Some(3)),
        ChoiceValue::sample(choice_list(List::Activities), "hiking", "Hiking", Some(4)),
    ])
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
        (List::Audience, vec!["families".to_string()]),
        (List::Activities, vec!["hiking".to_string()]),
        (List::Practices, vec![first_name(List::Practices)]),
    ]);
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
        values: FormValues::default(),
    };
    saved.values = FormValues::of_saved(&saved, false);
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
    let again = FormValues::of_saved(&saved, false);

    check!(record(&again) == record(&values));
    check!(again.name == values.name);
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

/// The related-project search is sent the words typed under the name it reads
/// them by.
#[test]
fn the_related_search_is_sent_what_it_reads() {
    let picker = super::RelatedPicker {
        name: "part_of",
        label: "Part of a larger project",
        help: "",
        picked: Vec::new(),
        single: true,
        not: "01ARZ3NDEKTSV4RRFFQ69G5FAV",
    };
    let html = picker.render_once().unwrap();
    check!(html.contains(r#"<input type="search" name="q" form="""#));
    check!(html.contains("?not=01ARZ3NDEKTSV4RRFFQ69G5FAV"));
    let query: super::RelatedQuery = serde_urlencoded::from_str("not=me&q=fern").unwrap();
    check!(query.q == "fern");
    check!(query.not == "me");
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
    let errors = check_form(&values, &Original::New, &Managers::Unchanged);
    let told = messages(&errors);
    for message in [
        "Enter the project's name.",
        "Describe the project.",
        "Add an image for the project.",
        "Choose who should take part.",
        "Explain how to get started.",
        "Choose where the project can be done.",
        "Choose at least one topic.",
        "Enter the contact person's name.",
        "Enter the contact person's email address.",
        "Choose whether the contact person is also the project manager.",
    ] {
        check!(told.iter().any(|told| told == message), "{message}");
    }
    // All of them are fields left unfilled, which hold the submit button.
    check!(errors.missing() == errors.len());
    check!(problem(&errors, ImageUrlInput::NAME).is_some());
    check!(problem(&errors, "goal").is_some());
    check!(problem(&errors, "task").is_some());

    check!(check_form(&filled(), &Original::New, &Managers::Unchanged).is_empty());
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
    check!(check_form(&values, &original, &Managers::Unchanged).is_empty());

    values.texts.insert(Text::Url, "ferns".to_string());
    let errors = check_form(&values, &original, &Managers::Unchanged);
    check!(messages(&errors) == ["Enter the whole link, starting with https:// or http://."]);
}

#[test]
fn a_name_is_held_to_the_limit_unless_kept_as_saved() {
    let longer = "é".repeat(NAME_LIMIT + 1);
    let mut values = filled();
    values.name = "é".repeat(NAME_LIMIT);
    check!(check_form(&values, &Original::New, &Managers::Unchanged).is_empty());
    values.name = longer.clone();
    let errors = check_form(&values, &Original::New, &Managers::Unchanged);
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
    check!(check_form(&values, &original, &Managers::Unchanged).is_empty());
    values.name = format!("{longer}!");
    let errors = check_form(&values, &original, &Managers::Unchanged);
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
    let errors = check_form(&values, &Original::New, &Managers::Unchanged);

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
    check!(problem(&errors, "year_completed").as_deref() == Some("Enter a year, such as 2024."));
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
    let errors = check_form(&values, &Original::New, &Managers::Unchanged);

    check!(problem(&errors, "address").as_deref() == Some("Enter the street address."));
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
    let errors = check_form(&values, &Original::New, &refused);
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
            Listing::Vocabulary(vocabulary) => vocabulary
                .names()
                .map(|name| CheckboxOption {
                    value: name.to_string(),
                    label: name.to_string(),
                })
                .collect(),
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
        image: ImageField {
            label: "Image link".to_string(),
            value: values.image.clone(),
            credit: Some(String::new()),
            layout: ImageLayout::Cover,
            heading: Some("Project image"),
            required: true,
            problem: errors.described_by(ImageUrlInput::NAME),
            errors: Some(errors.clone()),
            help: None,
        },
        tags: TagInput {
            value: values.tags.clone(),
            help: TagInput::PROJECT_HELP,
        },
        region: RegionEditor::new("regions", "project-regions", values.regions.clone()),
        errors,
        values,
        exchange: None,
        publishes: false,
        lists,
        just_saved: false,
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
fn each_section_heading_leads_with_its_icon() {
    let html = shell(&Original::New, filled(), FormErrors::new())
        .render_once()
        .unwrap();
    check!(html.matches(r#"<h2 id="add-section-"#).count() == 11);
    check!(
        html.matches(r#"class="add-section-title"><svg class="line-icon add-section-icon""#)
            .count()
            == 11
    );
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
    .chain(Text::ALL.iter().map(|text| text.name()))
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
