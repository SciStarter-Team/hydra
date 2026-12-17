//! A project as a record keyed by the names orrery's project form gives its
//! fields, which are the keys the schema page lists
//! ([`crate::schema::fields::PROJECT`]): how each key's value, read by its
//! kind ([`crate::api::fields::Kind::read`]), is saved on a [`ProjectAll`]
//! ([`apply`]), and the keys read in ways of their own (the managers, the
//! publications and the investigators). The API's `project/add` and the
//! project form both save through it, so a field means the same however it
//! arrives.

use anyhow::Error;
use common::{
    message::user::{IdentifierType, UserMatchRequest, UserMatchResponse},
    service::request,
};
use serde_json::Value;
use ulid::Ulid;

use crate::{
    api::fields::{Fixed, FixedAnswers, Picked, Read, Refused},
    contact::FlatContacts,
    participant_file::ParticipantFile,
    project::{
        ProjectPromotionTime,
        all::ProjectAll,
        investigator::ProjectInvestigator,
        reference::{ProjectReference, ReferenceType},
        where_and_how::{Months, Outside, When},
    },
    schema::fields::{
        PROJECT_DIFFICULTIES, PROJECT_LOCATION_TYPES, PROMOTE_ANYTIME, PROMOTE_NEVER,
        PROMOTE_ON_TARGET,
    },
};

/// The SciStarter accounts `value` names, by email address, as the project
/// form finds its managers: a list, or text separated by commas or
/// semicolons. Each must name an account: the address as written, or else
/// in lowercase.
pub async fn resolve_accounts(
    field: &str,
    value: &Value,
) -> Result<Result<Vec<Ulid>, Refused>, Error> {
    let refused = || Refused::new(field, format!("{field} must be a list of email addresses."));
    let names: Vec<String> = match value {
        Value::String(text) => text
            .replace(';', ",")
            .split(',')
            .map(str::to_string)
            .collect(),
        Value::Array(items) => match items
            .iter()
            .map(|item| item.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
        {
            Some(names) => names,
            None => return Ok(Err(refused())),
        },
        _ => return Ok(Err(refused())),
    };

    let mut accounts = Vec::new();
    for name in names
        .iter()
        .map(|name| name.trim())
        .filter(|name| !name.is_empty())
    {
        let mut found = account_with(name).await?;
        if found.is_none() && name.to_lowercase() != name {
            found = account_with(&name.to_lowercase()).await?;
        }
        let Some(account) = found else {
            return Ok(Err(Refused::new(
                field,
                format!("No SciStarter account has the address {name}."),
            )));
        };
        if !accounts.contains(&account) {
            accounts.push(account);
        }
    }
    Ok(Ok(accounts))
}

async fn account_with(email: &str) -> Result<Option<Ulid>, Error> {
    let matched: UserMatchResponse = request(
        "user.match",
        UserMatchRequest {
            identifier: email.to_string(),
            identifier_type: IdentifierType::Email,
        },
    )
    .await?;
    Ok(matched.user_id.and_then(|id| id.parse().ok()))
}

/// A list of objects, each with the text `parts` (and `required`, which each
/// must have), for the references or the investigators: each object's parts,
/// trimmed, in the order of `parts`.
fn rows(
    field: &str,
    value: &Value,
    required: &str,
    parts: &[&str],
) -> Result<Vec<Vec<String>>, Refused> {
    let rows = match value {
        Value::Null => return Ok(Vec::new()),
        Value::Array(rows) if rows.iter().all(Value::is_object) => rows,
        _ => {
            return Err(Refused::new(
                field,
                format!("{field} must be a list of objects."),
            ));
        }
    };
    let mut checked = Vec::new();
    for row in rows {
        let mut texts = Vec::new();
        for part in parts {
            match row.get(*part) {
                None => texts.push(String::new()),
                Some(Value::String(text)) => texts.push(text.trim().to_string()),
                Some(_) => {
                    return Err(Refused::new(
                        field,
                        format!("Each of {field}'s {part} must be text."),
                    ));
                }
            }
        }
        let needed = parts.iter().position(|part| *part == required);
        if needed.is_some_and(|at| texts[at].is_empty()) {
            return Err(Refused::new(
                field,
                format!("Each of {field} needs its {required}."),
            ));
        }
        checked.push(texts);
    }
    Ok(checked)
}

/// The publications about a project, each with its kind (`type`: orrery's
/// number for it, from 0 to 7, or its name), title (`label`) and link
/// (`url`), and a short and a full citation.
pub fn references(field: &str, value: &Value) -> Result<Vec<ProjectReference>, Refused> {
    let checked = rows(
        field,
        value,
        "label",
        &["label", "url", "citation", "detailed_citation"],
    )?;
    let sent = value.as_array().map(Vec::as_slice).unwrap_or_default();

    let mut references = Vec::new();
    for (row, sent) in checked.into_iter().zip(sent) {
        let reference_type = match sent.get("type") {
            None => Some(ReferenceType::Blog),
            Some(Value::Number(number)) => {
                number.as_i64().and_then(ReferenceType::from_orrery_code)
            }
            Some(Value::String(name)) => ReferenceType::ALL
                .into_iter()
                .find(|kind| kind.as_ref() == name),
            Some(_) => None,
        }
        .ok_or_else(|| {
            Refused::new(
                field,
                format!(
                    "Each of {field}'s type must be a number from 0 to {}.",
                    ReferenceType::ALL.len() - 1
                ),
            )
        })?;
        let [label, url, citation, detailed_citation] =
            <[String; 4]>::try_from(row).expect("four parts");
        if !crate::web_address::is_web_address(&url) {
            return Err(Refused::new(
                field,
                format!("Each of {field} needs a whole web address."),
            ));
        }
        references.push(ProjectReference {
            reference_id: Ulid::new(),
            entity_id: Ulid::default(),
            label,
            reference_type,
            url,
            citation,
            detailed_citation,
            sort_order: 0,
            orrery_id: None,
        });
    }
    Ok(references)
}

/// A project's principal investigators, each with a name and an
/// affiliation.
pub fn investigators(field: &str, value: &Value) -> Result<Vec<ProjectInvestigator>, Refused> {
    Ok(rows(field, value, "name", &["name", "affiliation"])?
        .into_iter()
        .map(|row| {
            let [name, affiliation] = <[String; 2]>::try_from(row).expect("two parts");
            ProjectInvestigator {
                investigator_id: Ulid::new(),
                entity_id: Ulid::default(),
                name,
                affiliation,
                sort_order: 0,
                orrery_id: None,
            }
        })
        .collect())
}

/// What `answer`, one of `answers`, means; empty for none.
pub fn meaning(answers: FixedAnswers, answer: Option<Fixed>) -> &'static str {
    answers
        .iter()
        .find(|(each, _)| Some(*each) == answer)
        .map_or("", |(_, meaning)| *meaning)
}

pub fn promotion_time(answer: Option<Fixed>) -> ProjectPromotionTime {
    match answer {
        Some(PROMOTE_NEVER) => ProjectPromotionTime::DoNotPromote,
        Some(PROMOTE_ON_TARGET) => ProjectPromotionTime::PreferOnTargetDate,
        _ => ProjectPromotionTime::PromoteAtAnyTime,
    }
}

fn names(picked: Vec<Picked>) -> Box<[String]> {
    picked
        .into_iter()
        .map(|picked| match picked {
            Picked::Entry(_, name) => name.to_string(),
            Picked::Choice(value) => value.name,
        })
        .collect()
}

fn slugs(picked: Vec<Picked>) -> std::collections::BTreeSet<String> {
    picked
        .into_iter()
        .filter_map(|picked| match picked {
            Picked::Choice(value) => Some(value.slug),
            Picked::Entry(..) => None,
        })
        .collect()
}

/// Save what was read for the field `key` to `proj`, or to its contacts in
/// `contacts`; false for a field it isn't how this saves.
pub fn apply(proj: &mut ProjectAll, contacts: &mut FlatContacts, key: &str, read: Read) -> bool {
    use Read::*;

    match (key, read) {
        ("goal", Text(v)) => proj.goal = v,
        ("task", Text(v)) => proj.task = v,
        ("description", Text(v)) => proj.description = v,
        ("image_credit", Text(v)) => proj.image_credit = v,
        ("presenter", Text(v)) => proj.presenter = v,
        ("specific_audience", Flag(v)) => proj.specific_audience = v,
        ("audience_groups", Listed(v)) => proj.audience_groups = slugs(v),
        ("audience", Listed(v)) => proj.audience = slugs(v),
        ("limited_to", Text(v)) => proj.limited_to = v,
        ("how_to_join", Text(v)) => proj.how_to_join = v,
        ("signup_url", Text(v)) => proj.signup_url = v,
        ("participation_schedule", Text(v)) => proj.participation_schedule = v,
        ("time_per_participation", OneListed(v)) => {
            proj.time_per_participation = match v {
                Some(Picked::Entry(id, _)) => id.to_string(),
                Some(Picked::Choice(value)) => value.slug,
                None => String::new(),
            }
        }
        ("difficulty", Fixed(v)) => {
            proj.difficulty = meaning(crate::schema::fields::PROJECT_DIFFICULTIES, v).to_string()
        }
        ("consent_statement", Text(v)) => proj.consent_statement = v,
        ("training_materials", Text(v)) => proj.training_materials = v,
        ("classroom_materials", Text(v)) => proj.classroom_materials = v,
        ("participant_files", Resources(v)) => {
            proj.participant_files = v
                .into_iter()
                .map(|(name, url)| ParticipantFile { name, url })
                .collect()
        }
        ("location_type", Fixed(v)) => {
            proj.location_type = meaning(PROJECT_LOCATION_TYPES, v).to_string()
        }
        ("regions_description", Text(v)) => proj.regions_description = v,
        ("location_description", Text(v)) => proj.location_description = v,
        ("location_name", Text(v)) => proj.location_name = v,
        ("address", Text(v)) => proj.address = v,
        ("city", Text(v)) => proj.city = v,
        ("state", Text(v)) => proj.state = v,
        ("zip", Text(v)) => proj.zip = v,
        ("country", Text(v)) => proj.country = v,
        ("other", Text(v)) => proj.other = v,
        ("location_landuse", Text(v)) => proj.location_landuse = v,
        ("entirely_online", Flag(v)) => proj.entirely_online = v,
        ("on_demand", Flag(v)) => proj.on_demand = v,
        ("in_person", Flag(v)) => proj.in_person = v,
        ("indoors", Flag(v)) => proj.indoors = v,
        ("outdoors", Flag(v)) => proj.outdoors = v,
        ("take_part_online", Flag(v)) => proj.take_part_online = v,
        ("take_part_at_home", Flag(v)) => proj.take_part_at_home = v,
        ("take_part_outdoors", Flag(v)) => proj.take_part_outdoors = v,
        ("take_part_at_a_place", Flag(v)) => proj.take_part_at_a_place = v,
        ("take_part_outside", Fixed(v)) => {
            proj.take_part_outside = Outside::from_key(meaning_key(v))
        }
        ("take_part_when", Fixed(v)) => proj.take_part_when = When::from_key(meaning_key(v)),
        ("take_part_months", FixedMany(v)) => {
            proj.take_part_months = Months::of(v.into_iter().filter_map(|month| match month {
                crate::api::fields::Fixed::Code(number) => Some(number),
                crate::api::fields::Fixed::Word(_) => None,
            }))
        }
        ("countries", Countries(v)) => proj.countries = v,
        ("begin", Time(v)) => proj.begin = v,
        ("end", Time(v)) => proj.end = v,
        ("month_completed", Whole(v)) => proj.month_completed = v.map(|v| v as i32),
        ("year_completed", Whole(v)) => proj.year_completed = v.map(|v| v as i32),
        ("topics", Listed(v)) => proj.topics = slugs(v),
        ("tags", Tags(v)) => proj.tags = v.replacing(&proj.tags),
        ("activities", Listed(v)) => proj.activities = slugs(v),
        ("practices", Listed(v)) => proj.practices = names(v),
        ("practices_how", Text(v)) => proj.practices_how = v,
        ("url", Text(v)) => proj.url = v,
        ("twitter_name", Text(v)) => proj.twitter_name = v,
        ("facebook_page", Text(v)) => proj.facebook_page = v,
        ("instagram_page", Text(v)) => proj.instagram_page = v,
        ("linkedin_page", Text(v)) => proj.linkedin_page = v,
        ("blog_url", Text(v)) => proj.blog_url = v,
        ("video_url", Text(v)) => proj.video_url = v,
        ("video_label", Text(v)) => proj.video_label = v,
        ("total_expense", Amount(v)) => proj.total_expense = v.map(|v| v as f32),
        ("materials", Text(v)) => proj.materials = v,
        ("mobile_app_url_android", Text(v)) => proj.mobile_app_url_android = v,
        ("mobile_app_url_ios", Text(v)) => proj.mobile_app_url_ios = v,
        ("participation_tasks", Listed(v)) => proj.participation_tasks = names(v),
        ("special_skills", Text(v)) => proj.special_skills = v,
        ("part_of", Related(v)) => proj.part_of = v.first().copied(),
        ("associated_projects", Related(v)) => proj.associated_projects = v.into_boxed_slice(),
        ("contact_name", Text(v)) => contacts.contact.name = v,
        ("contact_affiliation", Text(v)) => contacts.contact.affiliation = v,
        ("contact_email", Text(v)) => contacts.contact.email = v,
        ("contact_phone", Text(v)) => contacts.contact.phone = v,
        ("contact_address", Text(v)) => contacts.contact.address = v,
        ("notification_email", Text(v)) => contacts.notification_email = v,
        ("contact_is_manager", Flag(v)) => contacts.contact_is_manager = v,
        ("additional_contact_name", Text(v)) => contacts.additional.name = v,
        ("additional_contact_affiliation", Text(v)) => contacts.additional.affiliation = v,
        ("additional_contact_email", Text(v)) => contacts.additional.email = v,
        ("additional_contact_phone", Text(v)) => contacts.additional.phone = v,
        ("additional_contact_address", Text(v)) => contacts.additional.address = v,
        ("promotion_time", Fixed(v)) => proj.promotion_time = promotion_time(v),
        ("promotion_target", Time(v)) => proj.promotion_target = v,
        ("university_affiliation", Text(v)) => proj.university_affiliation = v,
        ("data_results", Text(v)) => proj.data_results = v,
        ("data_license", Text(v)) => proj.data_license = v,
        ("data_aggregation", Listed(v)) => proj.data_aggregation = names(v),
        ("data_publication_url", Text(v)) => proj.data_publication_url = v,
        ("metadata_publication_url", Text(v)) => proj.metadata_publication_url = v,
        ("data_visualization", Flag(v)) => proj.data_visualization = v,
        ("data_access", Listed(v)) => proj.data_access = names(v),
        ("data_consent", Listed(v)) => proj.data_consent = names(v),
        ("intended_outcomes", Listed(v)) => proj.intended_outcomes = names(v),
        ("outcome_other", Text(v)) => proj.outcome_other = v,
        ("sponsors", Listed(v)) => proj.sponsors = names(v),
        ("stakeholders", Listed(v)) => proj.stakeholders = names(v),
        _ => return false,
    }
    true
}

/// The word a fixed answer is sent and saved as; "" for none, or a code.
fn meaning_key(answer: Option<Fixed>) -> &'static str {
    match answer {
        Some(Fixed::Word(word)) => word,
        _ => "",
    }
}

/// Whether a field is one of the project's contacts.
pub fn is_contact(key: &str) -> bool {
    key.starts_with("contact_")
        || key.starts_with("additional_contact_")
        || key == "notification_email"
}

/// The answer of `answers` that means `meaning`, as a project saves it: the
/// inverse of [`meaning`]. `None` for a meaning none has.
pub fn answer_meaning(answers: FixedAnswers, meaning: &str) -> Option<Fixed> {
    answers
        .iter()
        .find(|(_, means)| *means == meaning)
        .map(|(answer, _)| *answer)
}

/// The answer saying when SciStarter may promote a project: the inverse of
/// [`promotion_time`].
pub fn promotion_answer(time: ProjectPromotionTime) -> Fixed {
    match time {
        ProjectPromotionTime::DoNotPromote => PROMOTE_NEVER,
        ProjectPromotionTime::PreferOnTargetDate => PROMOTE_ON_TARGET,
        ProjectPromotionTime::PromoteAtAnyTime => PROMOTE_ANYTIME,
    }
}

/// The difficulty a project saves, as its answer: the inverse of what
/// [`apply`] saves for `difficulty`.
pub fn difficulty_answer(difficulty: &str) -> Option<Fixed> {
    answer_meaning(PROJECT_DIFFICULTIES, difficulty)
}

/// Where a project is done, as its answer: the inverse of what [`apply`]
/// saves for `location_type`.
pub fn location_answer(location_type: &str) -> Option<Fixed> {
    answer_meaning(PROJECT_LOCATION_TYPES, location_type)
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;
    use crate::{
        project::{ProjectStatus, location::IN_A_RANGE},
        schema::fields::PROJECT_PROMOTION_TIMES,
    };

    #[test]
    fn fixed_answers_mean_hydras_values() {
        check!(meaning(PROJECT_LOCATION_TYPES, Some(Fixed::Word("NEAR"))) == IN_A_RANGE);
        check!(meaning(PROJECT_LOCATION_TYPES, None) == "");
        check!(promotion_time(Some(Fixed::Word("NEVER"))) == ProjectPromotionTime::DoNotPromote);
        for (code, status) in [(0, ProjectStatus::Pending), (5, ProjectStatus::Hidden)] {
            check!(ProjectStatus::from_orrery_code(code) == Some(status));
        }
    }

    #[test]
    fn references_take_their_kind_by_number_or_name() {
        let sent = json!([
            {"label": "Paper", "url": "https://example.org/p", "type": 2},
            {"label": " Post ", "url": "https://example.org/b", "type": "Other media"},
            {"label": "Note", "url": "https://example.org/n"},
        ]);
        let read = references("references", &sent).unwrap();
        check!(read[0].reference_type == ReferenceType::PeerReviewed);
        check!(read[1].reference_type == ReferenceType::OtherMedia);
        check!(read[1].label == "Post");
        check!(read[2].reference_type == ReferenceType::Blog);
    }

    #[test]
    fn references_are_refused_as_orrery_refuses_them() {
        let refused = |value| references("references", &value).unwrap_err().message;
        check!(refused(json!({"label": "x"})) == "references must be a list of objects.");
        check!(
            refused(json!([{"url": "https://example.org"}]))
                == "Each of references needs its label."
        );
        check!(refused(json!([{"label": 7}])) == "Each of references's label must be text.");
        check!(
            refused(json!([{"label": "x", "url": "https://example.org", "type": 8}]))
                == "Each of references's type must be a number from 0 to 7."
        );
        check!(
            refused(json!([{"label": "x", "url": "nowhere"}]))
                == "Each of references needs a whole web address."
        );
        check!(references("references", &json!(null)).unwrap().is_empty());
    }

    #[test]
    fn investigators_need_a_name() {
        let read = investigators(
            "investigators",
            &json!([{"name": "Ada", "affiliation": "UCL"}]),
        )
        .unwrap();
        check!(read[0].name == "Ada");
        check!(investigators("investigators", &json!([{"affiliation": "UCL"}])).is_err());
    }

    #[test]
    fn every_answer_is_found_by_what_it_means() {
        for answers in [
            PROJECT_DIFFICULTIES,
            PROJECT_LOCATION_TYPES,
            PROJECT_PROMOTION_TIMES,
        ] {
            for (answer, means) in answers {
                check!(answer_meaning(answers, means) == Some(*answer));
                check!(meaning(answers, Some(*answer)) == *means);
            }
        }
        check!(location_answer("") == None);
    }

    #[test]
    fn a_promotion_time_is_its_answer_and_back() {
        for time in [
            ProjectPromotionTime::DoNotPromote,
            ProjectPromotionTime::PreferOnTargetDate,
            ProjectPromotionTime::PromoteAtAnyTime,
        ] {
            check!(promotion_time(Some(promotion_answer(time))) == time);
        }
    }
}
