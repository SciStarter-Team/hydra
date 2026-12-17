//! What's wrong with the project form as it stands ([`check`]), as orrery's
//! project form says it (src/project/form/check.rs there): one set of rules
//! for adding and editing, with the checks the Vue forms meant to make and
//! didn't: every link is checked as one, an area needs its map and an
//! address its street, and a manager's address must be an account's.
//!
//! Editing, what the editor leaves alone isn't checked: an older or
//! imported project saved without an image, a contact, or a short enough
//! goal may still be edited.

use jiff::civil::Date;

use super::{
    build::{Managers, Original},
    countries::FIELD as COUNTRIES,
    values::{FormValues, List, Text, TextKind},
};
use crate::{
    add::words::{description_missing, image_missing, name_missing},
    api::fields::Kind,
    audience::form::AudienceChoices,
    component::{
        detail_page::name::NameProblem,
        floating_field::{FormError, FormErrors},
        image_field::ImageUrlInput,
    },
    project::{
        location::{PlaceGiven, PlaceOf, missing_place},
        rules::Summary,
        where_and_how::When,
    },
    rewrite::Described,
    schema::fields::{DONE_AT_AN_ADDRESS, DONE_IN_A_RANGE, PROJECT, PROMOTE_ON_TARGET},
    social_accounts::Account,
};

/// The most characters a resource's name may have.
pub use crate::api::fields::RESOURCE_NAME_LIMIT;

/// The field a reference's part is told under.
pub fn reference_field(key: u32, part: &str) -> String {
    format!("references[{key}][{part}]")
}

/// The field an investigator's name is told under.
pub fn investigator_field(key: u32) -> String {
    format!("investigators[{key}][name]")
}

/// The field a resource's part is told under.
pub fn resource_field(key: u32, part: &str) -> String {
    format!("resources[{key}][{part}]")
}

/// The earliest and latest years a project can have been completed in.
pub const COMPLETION_YEARS: std::ops::RangeInclusive<i64> = 1900..=2100;

/// What a link that isn't one is told.
const NOT_A_LINK: &str = "Enter the whole link, starting with https:// or http://.";

/// What an email address that isn't one is told.
const NOT_AN_EMAIL: &str = "Enter a whole email address, such as name@example.org.";

/// How many topics a project may pick, if there's a limit.
pub fn topics_max() -> Option<usize> {
    match PROJECT.field(List::Topics.name()).map(|field| field.kind) {
        Some(Kind::Listed { max, .. }) => max,
        _ => None,
    }
}

/// The guidance over the topics, with the number allowed in words.
pub fn topics_help() -> String {
    const WORDS: [&str; 6] = ["", "one", "two", "three", "four", "five"];
    match topics_max() {
        None | Some(0) => "Choose the topics that best describe your project.".to_string(),
        Some(1) => "Choose the topic that best describes your project.".to_string(),
        Some(max) => format!(
            "Choose up to {} topics that best describe your project.",
            WORDS
                .get(max)
                .map(|word| word.to_string())
                .unwrap_or(max.to_string())
        ),
    }
}

/// Everything wrong with `values` as a submission for `original`, with the
/// accounts its managers field names found as `managers`, who it's for
/// chosen from `audience`, and `unknown` the codes among its countries that
/// name no country ([`crate::project::where_and_how::Country::unknown`]).
pub fn check(
    values: &FormValues,
    original: &Original,
    managers: &Managers,
    audience: &AudienceChoices,
    unknown: &[String],
) -> FormErrors {
    let mut errors = FormErrors::new();
    let changed_text = |text: Text| original.changed(values, |v| v.text(text));
    let text = |text: Text| values.text(text).trim();

    // Its name.
    let name_changed = original.changed(values, |v| v.name.trim());
    match NameProblem::of(&values.name, name_changed) {
        None => {}
        Some(problem @ NameProblem::Missing) => {
            errors.require("name", &problem.message(name_missing(Described::Project)))
        }
        Some(problem @ NameProblem::TooLong) => {
            errors.refuse("name", &problem.message(name_missing(Described::Project)))
        }
    }

    // Where, when and how, in the form's order: how people take part,
    // where, then when.
    let ways_changed = original.changed(values, |v| &v.ways);
    if ways_changed && values.ways.is_empty() {
        errors.require("take_part", "Choose at least one way people take part.");
    }
    if values.asks_outside()
        && (ways_changed || original.changed(values, |v| &v.outside))
        && values.outside.is_none()
    {
        errors.require(
            "take_part_outside",
            "Choose whether people will be outside.",
        );
    }
    let location_changed = original.changed(values, |v| &v.location_type)
        || original.changed(values, |v| &v.in_countries);
    if location_changed && values.location_type.is_none() {
        errors.require("location_type", "Choose where the project can be done.");
    }
    if values.in_countries && (location_changed || original.changed(values, |v| &v.countries)) {
        if values.countries.is_empty() {
            errors.require(COUNTRIES, "Choose at least one country.");
        } else if let Some(unknown) = unknown.first() {
            errors.refuse(
                COUNTRIES,
                &format!("{unknown} isn't a country we know. Choose one from the list."),
            );
        }
    }
    if values.location_type == Some(DONE_IN_A_RANGE)
        && !values.in_countries
        && (location_changed || original.changed(values, |v| &v.regions))
        && values.regions.trim().is_empty()
    {
        errors.require("regions", super::AREA_HELP);
    }
    // At one place, as an event's: an address or a city, told under the
    // place search.
    let place_changed = [Text::LocationName, Text::Address, Text::City]
        .into_iter()
        .any(changed_text)
        || original.changed(values, |v| &v.place_query);
    if values.location_type == Some(DONE_AT_AN_ADDRESS)
        && (location_changed || place_changed)
        && let Some(missing) = missing_place(PlaceGiven {
            location_name: text(Text::LocationName),
            address: text(Text::Address),
            city: text(Text::City),
            latitude: &values.latitude,
            longitude: &values.longitude,
            place_query: &values.place_query,
        })
    {
        let error = FormError::missing(Text::Address.name(), missing.message(PlaceOf::Project));
        errors.push(match missing.marks_address_fields() {
            true => error.also(Text::City.name()),
            false => error,
        });
    }

    // When people can take part, and until when.
    let when_changed = original.changed(values, |v| &v.when);
    if when_changed && values.when.is_none() {
        errors.require("take_part_when", "Choose when people can take part.");
    }
    if values.when == Some(When::Season)
        && (when_changed || original.changed(values, |v| &v.months))
        && values.months.is_empty()
    {
        errors.require("take_part_months", "Choose the months it's in season.");
    }
    if original.changed(values, |v| &v.end) && date(&values.end).is_err() {
        errors.refuse("end", "Enter the date as year, month and day.");
    }
    // When it was completed, under its status.
    if original.changed(values, |v| &v.month_completed)
        && !matches!(whole(&values.month_completed), Ok(None) | Ok(Some(1..=12)))
    {
        errors.refuse("month_completed", "Choose a month.");
    }
    if original.changed(values, |v| &v.year_completed)
        && !match whole(&values.year_completed) {
            Ok(None) => true,
            Ok(Some(year)) => COMPLETION_YEARS.contains(&year),
            Err(()) => false,
        }
    {
        errors.refuse("year_completed", "Choose a year.");
    }

    // The project's details.
    if original.changed(values, |v| &v.image) && values.image.trim().is_empty() {
        errors.require(ImageUrlInput::NAME, image_missing(Described::Project));
    }
    for (summary, field) in [(Summary::Goal, Text::Goal), (Summary::Task, Text::Task)] {
        if changed_text(field)
            && let Some(message) = summary.problem(values.text(field), None)
        {
            let blank = values.text(field).trim().is_empty();
            if blank {
                errors.require(field.name(), &message);
            } else {
                errors.refuse(field.name(), &message);
            }
        }
    }
    if changed_text(Text::Description) && text(Text::Description).is_empty() {
        errors.require(
            Text::Description.name(),
            description_missing(Described::Project),
        );
    }

    // Who can participate.
    values.audience.check(
        &mut errors,
        Described::Project,
        audience,
        original.saved().map(|saved| &saved.values.audience),
    );

    // Its links and sign-up.
    check_texts(
        &mut errors,
        values,
        original,
        &[Text::Url, Text::SignupUrl, Text::VideoUrl],
    );
    let account_text = |account: Account| match account {
        Account::Facebook => Text::FacebookPage,
        Account::Instagram => Text::InstagramPage,
        Account::LinkedIn => Text::LinkedinPage,
        Account::X => Text::TwitterName,
    };
    values
        .accounts()
        .check(&mut errors, |account| changed_text(account_text(account)));

    // What it costs.
    if original.changed(values, |v| &v.total_expense) && amount(&values.total_expense).is_err() {
        errors.refuse("total_expense", "Enter an amount, such as 12.50.");
    }

    // Taking part.
    if changed_text(Text::HowToJoin) && text(Text::HowToJoin).is_empty() {
        errors.require(Text::HowToJoin.name(), "Explain how to get started.");
    }
    check_texts(
        &mut errors,
        values,
        original,
        &[Text::TrainingMaterials, Text::ClassroomMaterials],
    );
    let mut names: Vec<&str> = Vec::new();
    for resource in values.resources.iter().filter(|row| !row.is_blank()) {
        let name = resource.name.trim();
        let url = resource.url.trim();
        let name_field = resource_field(resource.key, "name");
        if name.is_empty() {
            errors.refuse(&name_field, "Name this resource.");
        } else if name.chars().count() > RESOURCE_NAME_LIMIT {
            errors.refuse(
                &name_field,
                "Shorten this resource's name to 255 characters or fewer.",
            );
        } else if names.contains(&name) {
            errors.refuse(
                &name_field,
                "Another resource has this name. Give each its own.",
            );
        }
        names.push(name);
        let url_field = resource_field(resource.key, "url");
        if url.is_empty() {
            errors.refuse(&url_field, "Upload this resource, or enter its link.");
        } else if !crate::web_address::is_web_address(url) {
            errors.refuse(&url_field, NOT_A_LINK);
        }
    }

    // What participants need.
    check_texts(
        &mut errors,
        values,
        original,
        &[Text::AndroidApp, Text::IosApp],
    );

    // Helping people find it.
    let topics = values.list(List::Topics);
    if original.changed(values, |v| v.list(List::Topics)) {
        if topics.is_empty() {
            errors.require(List::Topics.name(), "Choose at least one topic.");
        } else if topics_max().is_some_and(|max| max > 0 && topics.len() > max) {
            errors.refuse(List::Topics.name(), &topics_help());
        }
    }

    // Who's behind it.
    if changed_text(Text::ContactName) && text(Text::ContactName).is_empty() {
        errors.require(Text::ContactName.name(), "Enter the contact person's name.");
    }
    if changed_text(Text::ContactEmail) && text(Text::ContactEmail).is_empty() {
        errors.require(
            Text::ContactEmail.name(),
            "Enter the contact person's email address.",
        );
    }
    check_texts(
        &mut errors,
        values,
        original,
        &[
            Text::ContactEmail,
            Text::NotificationEmail,
            Text::ManagerEmail,
        ],
    );
    if original.changed(values, |v| &v.contact_is_manager) && values.contact_is_manager.is_none() {
        errors.require(
            "contact_is_manager",
            "Choose whether the contact person is also the project manager.",
        );
    }
    if original.changed(values, |v| &v.managers)
        && let Managers::Refused(message) = managers
    {
        errors.refuse("managers", message);
    }

    // Promotion.
    if values.promotion_time == Some(PROMOTE_ON_TARGET)
        && (original.changed(values, |v| &v.promotion_time)
            || original.changed(values, |v| &v.promotion_target))
    {
        let message = "Choose the date you'd like the project promoted.";
        match date(&values.promotion_target) {
            Ok(Some(_)) => {}
            Ok(None) => errors.require("promotion_target", message),
            Err(()) => errors.refuse("promotion_target", message),
        }
    }
    for reference in values.references.iter().filter(|row| !row.is_blank()) {
        if reference.label.trim().is_empty() {
            errors.refuse(
                &reference_field(reference.key, "label"),
                "Enter the publication's title.",
            );
        }
        if !crate::web_address::is_web_address(reference.url.trim()) {
            errors.refuse(&reference_field(reference.key, "url"), NOT_A_LINK);
        }
    }

    // Research.
    for investigator in values.investigators.iter().filter(|row| !row.is_blank()) {
        if investigator.name.trim().is_empty() {
            errors.refuse(
                &investigator_field(investigator.key),
                "Enter the investigator's name.",
            );
        }
    }
    check_texts(
        &mut errors,
        values,
        original,
        &[Text::DataUrl, Text::MetadataUrl],
    );

    errors
}

/// Checks the changed `texts` that are links or email addresses as such.
fn check_texts(errors: &mut FormErrors, values: &FormValues, original: &Original, texts: &[Text]) {
    for text in texts {
        if !original.changed(values, |v| v.text(*text)) {
            continue;
        }
        let value = values.text(*text).trim();
        if value.is_empty() {
            continue;
        }
        match text.kind() {
            TextKind::Url if !crate::web_address::is_web_address(value) => {
                errors.refuse(text.name(), NOT_A_LINK)
            }
            TextKind::Email if !crate::contact::plausible_email(value) => {
                errors.refuse(text.name(), NOT_AN_EMAIL)
            }
            _ => {}
        }
    }
}

/// A date field's date: `None` when it's blank.
pub(super) fn date(text: &str) -> Result<Option<Date>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    Date::strptime("%Y-%m-%d", text).map(Some).map_err(|_| ())
}

/// A whole number field's number: `None` when it's blank.
pub(super) fn whole(text: &str) -> Result<Option<i64>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse().map(Some).map_err(|_| ())
}

/// An amount of money, as typed: "$1,250.00" is 1250.00. `None` when it's
/// blank.
pub(super) fn amount(text: &str) -> Result<Option<f64>, ()> {
    let text: String = text
        .trim()
        .trim_start_matches('$')
        .chars()
        .filter(|c| *c != ',')
        .collect();
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<f64>() {
        Ok(amount) if amount.is_finite() && amount >= 0.0 => Ok(Some(amount)),
        _ => Err(()),
    }
}
