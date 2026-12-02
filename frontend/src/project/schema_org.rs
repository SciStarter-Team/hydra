//! A project as schema.org describes one
//! (<https://schema.org/ResearchProject>), in JSON-LD, for search engines
//! and other machines reading its page, as orrery's `project::schema_org`
//! describes it.

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::{detail::ProjectDetail, location::Where};
use crate::{
    component::detail_page::{ReviewForDisplay, markdown::site},
    entity::EntityKind,
};

/// The most reviews the description names.
pub const REVIEWS_DESCRIBED: usize = 5;

/// The project, with the reviews its page shows, as a schema.org
/// `ResearchProject`.
pub fn project(project: &ProjectDetail, reviews: &[ReviewForDisplay]) -> Value {
    let mut described = Map::new();
    let mut set = |key: &str, value: Value| {
        described.insert(key.to_owned(), value);
    };

    set("@context", json!("https://schema.org"));
    set("@type", json!("ResearchProject"));
    set("name", json!(project.name));
    set("url", json!(project.page_url()));
    if !project.image.is_empty() {
        set("logo", json!(project.image));
        set("image", json!([project.image]));
    }

    let description = crate::rich_text::plain_text(&project.description);
    let description = description.trim();
    if !description.is_empty() {
        set("description", json!(description));
    }

    // Who presents it: the organization it belongs to. Whether that's a
    // person or an organization isn't recorded; nearly all are
    // organizations.
    if !project.presenter.is_empty() {
        set(
            "parentOrganization",
            json!({"@type": "Organization", "name": project.presenter}),
        );
    }

    match &project.location {
        Where::Unstated | Where::Online => {}
        place => set("areaServed", json!(place.label())),
    }

    let same_as: Vec<&str> = project
        .url
        .iter()
        .map(String::as_str)
        .chain(project.social.iter().map(|social| social.url.as_str()))
        .collect();
    if !same_as.is_empty() {
        set("sameAs", json!(same_as));
    }

    if !project.audience.is_empty() {
        let audiences: Vec<Value> = project
            .audience
            .iter()
            .map(|ages| json!({"@type": "Audience", "audienceType": ages.name}))
            .collect();
        set("audience", Value::Array(audiences));
    }
    if !project.topics.is_empty() {
        let topics: Vec<Value> = project
            .topics
            .iter()
            .map(|topic| json!({"@type": "Thing", "name": topic.name}))
            .collect();
        set("knowsAbout", Value::Array(topics));
    }
    if !project.tags.is_empty() {
        set("keywords", json!(project.tags.join(", ")));
    }

    if let Some(parent) = &project.part_of {
        set(
            "memberOf",
            json!({
                "@type": if parent.kind == EntityKind::Event { "Event" } else { "ResearchProject" },
                "name": parent.name,
                "url": format!("{}{}", site(), parent.path),
            }),
        );
    }

    if !reviews.is_empty() {
        let reviews: Vec<Value> = reviews
            .iter()
            .take(REVIEWS_DESCRIBED)
            .map(|review| {
                let mut described = json!({
                    "@type": "Review",
                    "author": {"@type": "Person", "name": review.user_handle},
                    "reviewBody": review.text.trim(),
                });
                if let Ok(when) = review.when.parse::<Timestamp>() {
                    described["datePublished"] = json!(when.strftime("%Y-%m-%d").to_string());
                }
                described
            })
            .collect();
        set("review", Value::Array(reviews));
    }

    Value::Object(described)
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use common::timestring::TimeString;

    use super::*;
    use crate::project::detail::{
        PartOf,
        tests::{at, inspector},
    };

    #[test]
    fn a_project_is_a_research_project() {
        let reviews = vec![ReviewForDisplay {
            user_id: ulid::Ulid::nil().to_string(),
            user_handle: "stargazer".into(),
            user_image: String::new(),
            text: "A very useful project.".into(),
            when: TimeString::from(at("2026-11-11T12:00:00Z")),
        }];
        let site = site();

        check!(
            project(&inspector(), &reviews)
                == json!({
                    "@context": "https://schema.org",
                    "@type": "ResearchProject",
                    "name": "Artifact InSPECtor",
                    "url": format!("{site}/projects/artifact-inspector"),
                    "logo": "https://media.scistarter.org/inspector.png",
                    "image": ["https://media.scistarter.org/inspector.png"],
                    "description": "Telescope images often contain false features.",
                    "parentOrganization": {"@type": "Organization", "name": "NASA"},
                    "areaServed": "Global, anywhere on the planet",
                    "sameAs": ["https://www.zooniverse.org/projects/inspector"],
                    "audience": [{"@type": "Audience", "audienceType": "Adults"}],
                    "knowsAbout": [
                        {"@type": "Thing", "name": "Physics"},
                        {"@type": "Thing", "name": "Astronomy & Space"},
                    ],
                    "keywords": "nasa, universe",
                    "review": [{
                        "@type": "Review",
                        "author": {"@type": "Person", "name": "stargazer"},
                        "datePublished": "2026-11-11",
                        "reviewBody": "A very useful project.",
                    }],
                })
        );
    }

    #[test]
    fn a_project_belongs_to_the_one_it_is_part_of() {
        let mut described = inspector();
        described.part_of = Some(PartOf {
            name: "Ocean Week".into(),
            kind: EntityKind::Event,
            path: "/events/ocean-week".into(),
        });

        let value = project(&described, &[]);

        check!(
            value["memberOf"]
                == json!({"@type": "Event", "name": "Ocean Week", "url": format!("{}/events/ocean-week", site())})
        );
        check!(value.get("review") == None);
    }
}
