//! The schema page, `/schema`: what a project and an event added through
//! the forms are made of, field by field, and how to send each through the
//! API, so that an integration's records look as though they came in
//! through the forms. The fields are described in [`fields`], which the
//! API reads them by too; the answers each offers are read from its kind
//! ([`Answers`]): a fixed set from the table, a list from the lists staff
//! keep ([`crate::choice`]) or from code ([`Vocabulary`]).
//!
//! orrery's Vue page listed every attribute of an entity type at
//! `/schema/<type>`; those addresses lead here.

pub mod fields;

use anyhow::Error;
use poem::{Response, handler, web::Path, web::Redirect};
use sailfish::TemplateOnce;

use self::fields::{Api, Field, Required, SCHEMAS};
use crate::{
    api::fields::{Fixed, Listing},
    choice::{ChoiceList, ChoiceLists, ChoiceValue},
    component::{Component, Head, StandardLayout},
    middleware::authorization::Authenticated,
    project::field::Vocabulary,
};

/// The schema page.
/// GET /schema
#[handler]
pub async fn schema_page(Authenticated(user_info): Authenticated) -> Result<Response, Error> {
    // Without the lists' values, the fields are still worth showing.
    let lists = ChoiceLists::load().await.unwrap_or_else(|err| {
        tracing::error!("Schema page left out the lists' values: {err:#}");
        ChoiceLists::default()
    });

    let layout = StandardLayout::new("/schema", SchemaContent { lists })
        .prepare(user_info.clone())
        .await?;

    let page = SchemaPage {
        head: Head::default().prepare(None).await?,
        layout,
    };

    Ok(page.into_response(None).await?)
}

/// The Vue page's address for an entity type's schema: this page, at that
/// type's part, if it has one.
/// GET /schema/:entity_type
#[handler]
pub fn old_schema_address(Path(entity_type): Path<String>) -> Redirect {
    Redirect::permanent(schema_address(&entity_type))
}

/// Where the page tells of `entity_type`.
fn schema_address(entity_type: &str) -> String {
    match SCHEMAS
        .iter()
        .find(|schema| schema.kind.noun().eq_ignore_ascii_case(entity_type))
    {
        Some(schema) => format!("/schema#{}", schema.id()),
        None => "/schema".to_string(),
    }
}

/// One value of a list, as the page shows it: by orrery's id for it, which
/// the API takes, or its slug, which it also takes, for a value orrery
/// doesn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub id: String,
    pub name: String,
}

impl Shown {
    fn of(value: &ChoiceValue) -> Self {
        Shown {
            id: value
                .orrery_id
                .map_or_else(|| value.slug.clone(), |id| id.to_string()),
            name: value.name.clone(),
        }
    }
}

/// The answers a field offers.
#[derive(Debug, Clone, PartialEq)]
pub enum Answers {
    /// Values of a list: those still offered, in the order offered, grouped
    /// by the question each answers when they answer more than one (the
    /// three lists an event's "Event type" picks from). `max` is how many
    /// the form allows, if it limits them.
    Listed {
        groups: Vec<(Option<&'static str>, Vec<Shown>)>,
        max: Option<usize>,
    },

    /// A fixed set, each value as it's sent (JSON) and what it means.
    Fixed(Vec<(String, &'static str)>),
}

impl Answers {
    /// The answers `field` offers, with the lists' values from `lists`;
    /// `None` for a field that offers none, or a list with no values.
    pub fn of(field: &Field, lists: &ChoiceLists) -> Option<Answers> {
        if let Some(answers) = field.kind.answers() {
            return Some(Answers::Fixed(
                answers
                    .iter()
                    .map(|(answer, meaning)| (Fixed::json(*answer), *meaning))
                    .collect(),
            ));
        }
        let max = match field.kind {
            crate::api::fields::Kind::Listed { max, .. } => max,
            _ => None,
        };
        let groups = match field.kind.listing()? {
            Listing::Vocabulary(vocabulary) => vec![(None, vocabulary_shown(vocabulary))],
            Listing::Choice(list) => vec![(None, offered(lists, list))],
            Listing::EventTypes => ChoiceList::EVENT_TYPES
                .iter()
                .map(|list| (Some(list.heading()), offered(lists, *list)))
                .filter(|(_, values)| !values.is_empty())
                .collect(),
        };
        let answers = Answers::Listed { groups, max };
        (answers.len() > 0).then_some(answers)
    }

    /// How many answers it offers.
    pub fn len(&self) -> usize {
        match self {
            Answers::Listed { groups, .. } => groups.iter().map(|(_, values)| values.len()).sum(),
            Answers::Fixed(pairs) => pairs.len(),
        }
    }
}

fn vocabulary_shown(vocabulary: Vocabulary) -> Vec<Shown> {
    vocabulary
        .0
        .iter()
        .map(|(id, name)| Shown {
            id: id.to_string(),
            name: name.to_string(),
        })
        .collect()
}

fn offered(lists: &ChoiceLists, list: ChoiceList) -> Vec<Shown> {
    lists
        .get(list)
        .iter()
        .filter(|value| value.deprecated.is_none())
        .map(Shown::of)
        .collect()
}

/// Plain text as HTML, with what's in backticks as code.
pub fn prose(text: &str) -> String {
    let mut html = String::with_capacity(text.len() + 16);
    for (i, part) in text.split('`').enumerate() {
        let escaped = escape(part);
        if i % 2 == 1 {
            html.push_str("<code>");
            html.push_str(&escaped);
            html.push_str("</code>");
        } else {
            html.push_str(&escaped);
        }
    }
    html
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            c => escaped.push(c),
        }
    }
    escaped
}

/// How many answers a field may show before they're folded away.
const SHOWN_ANSWERS: usize = 8;

#[derive(TemplateOnce)]
#[template(path = "pages/schema.stpl.html")]
struct SchemaPage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<SchemaContent> as Component>::Prepared,
}

#[derive(TemplateOnce)]
#[template(path = "pages/schema_content.stpl.html")]
struct SchemaContent {
    /// Every list's values, which fields picking from them offer.
    lists: ChoiceLists,
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::Value;

    use super::*;
    use crate::schema::fields::Schema;

    #[test]
    fn prose_marks_code_and_escapes_the_rest() {
        check!(
            prose("Send `{\"value\": 1}` & more")
                == "Send <code>{&quot;value&quot;: 1}</code> &amp; more"
        );
        check!(prose("plain") == "plain");
    }

    #[test]
    fn fixed_answers_are_shown_as_json() {
        let field = fields::EVENT.field("admission").unwrap();
        let Some(Answers::Fixed(pairs)) = Answers::of(field, &ChoiceLists::default()) else {
            panic!("admission has fixed answers");
        };
        check!(pairs[0] == ("\"free\"".to_string(), "Free"));
        let field = fields::PROJECT.field("status").unwrap();
        let Some(Answers::Fixed(pairs)) = Answers::of(field, &ChoiceLists::default()) else {
            panic!("status has fixed answers");
        };
        check!(pairs[1] == ("1".to_string(), "Active"));
    }

    fn value(list: ChoiceList, slug: &str, orrery_id: Option<i64>) -> ChoiceValue {
        ChoiceValue {
            list,
            slug: slug.into(),
            name: slug.to_uppercase(),
            position: 0,
            orrery_id,
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        }
    }

    #[test]
    fn event_types_are_grouped_by_the_question_each_answers() {
        let lists = ChoiceLists::of([
            value(ChoiceList::EventFormat, "hands-on", Some(404)),
            value(ChoiceList::EventVenue, "library", Some(406)),
            value(ChoiceList::EventFormat, "online", Some(405)),
        ]);
        let field = fields::EVENT.field("event_type").unwrap();
        let Some(Answers::Listed { groups, max }) = Answers::of(field, &lists) else {
            panic!("event_type picks from lists");
        };
        check!(max == None);
        check!(groups.len() == 2);
        check!(groups[0].0 == Some("Event format"));
        check!(groups[0].1.len() == 2);
        check!(groups[1].0 == Some("Kind of venue"));
    }

    #[test]
    fn a_value_orrery_lacks_is_shown_by_its_slug() {
        let lists = ChoiceLists::of([
            value(ChoiceList::Topic, "birds", Some(11)),
            value(ChoiceList::Topic, "fungi", None),
        ]);
        let field = fields::EVENT.field("topics").unwrap();
        let Some(Answers::Listed { groups, max }) = Answers::of(field, &lists) else {
            panic!("topics pick from a list");
        };
        check!(max == Some(crate::event::TOPIC_LIMIT));
        let ids: Vec<&str> = groups[0].1.iter().map(|shown| shown.id.as_str()).collect();
        check!(ids == ["11", "fungi"]);
        check!(Answers::of(field, &ChoiceLists::default()).is_none());
    }

    /// An event's joining instructions go in its description; the API goes
    /// on taking them apart from it, which the page doesn't say.
    #[test]
    fn an_events_instructions_are_taken_but_not_listed() {
        let page = SchemaContent {
            lists: ChoiceLists::default(),
        }
        .render_once()
        .unwrap();
        check!(!page.contains(r#"id="event-how_to_join""#));
        check!(page.contains(r#"id="event-description""#));
        check!(page.contains(r#"id="project-how_to_join""#));
        check!(fields::EVENT.sent("how_to_join").is_some());
    }

    #[test]
    fn every_field_is_described_once_per_kind() {
        for schema in SCHEMAS {
            let mut keys: Vec<&str> = schema.fields().map(|field| field.key).collect();
            let count = keys.len();
            keys.sort();
            keys.dedup();
            check!(
                keys.len() == count,
                "{} lists a field twice",
                schema.kind.noun()
            );
        }
    }

    #[test]
    fn the_examples_are_json() {
        for schema in SCHEMAS {
            check!(serde_json::from_str::<Value>(schema.example).is_ok());
        }
    }

    /// The fields an example sends, but `key`, are ones the page lists.
    #[test]
    fn the_examples_send_only_fields_on_the_page() {
        let check_example = |schema: &Schema| {
            let Value::Object(sent) = serde_json::from_str(schema.example).unwrap() else {
                panic!("{} example is an object", schema.kind.noun());
            };
            for key in sent.keys() {
                check!(
                    schema.sent(key).is_some(),
                    "{} sends {key}",
                    schema.kind.noun()
                );
                check!(
                    schema.unlisted.iter().all(|field| field.key != key),
                    "{} sends {key}, which isn't on the page",
                    schema.kind.noun()
                );
            }
        };
        SCHEMAS.iter().for_each(check_example);
    }

    #[test]
    fn the_old_addresses_lead_to_their_kinds() {
        check!(schema_address("Project") == "/schema#project");
        check!(schema_address("event") == "/schema#event");
        check!(schema_address("Tool") == "/schema");
    }
}
