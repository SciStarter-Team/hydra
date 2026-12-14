//! A project as schema.org describes one
//! (<https://schema.org/ResearchProject>), in JSON-LD, for search engines
//! and other machines reading its page, as orrery's `project::schema_org`
//! describes it.

use jiff::Timestamp;
use serde_json::{Map, Value, json};

use super::{detail::ProjectDetail, location::Where};
use crate::component::detail_page::{ReviewForDisplay, markdown::site};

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

    let audiences = project.who.schema_org();
    if !audiences.is_empty() {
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

    // A larger project, as what it is; a larger event, by reference
    // ([`Parent::reference`](crate::component::detail_page::parent::Parent::reference)).
    if let Some(parent) = &project.part_of {
        let member_of = if parent.is_event {
            parent.reference()
        } else {
            json!({
                "@type": "ResearchProject",
                "name": parent.name,
                "url": format!("{}{}", site(), parent.path),
            })
        };
        set("memberOf", member_of);
    }

    if !reviews.is_empty() {
        let reviews: Vec<Value> = reviews
            .iter()
            .take(REVIEWS_DESCRIBED)
            .map(|review| {
                let mut described = json!({
                    "@type": "Review",
                    "author": {"@type": "Person", "name": review.author},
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
    use crate::component::detail_page::parent::Parent;
    use crate::project::detail::tests::{at, inspector};

    #[test]
    fn a_project_is_a_research_project() {
        let reviews = vec![ReviewForDisplay {
            user_id: ulid::Ulid::nil().to_string(),
            author: "stargazer".into(),
            public: true,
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
                    "audience": [{"@type": "PeopleAudience", "suggestedMinAge": 18}],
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
        described.part_of = Some(Parent {
            name: "Ocean Week".into(),
            path: "/events/ocean-week".into(),
            is_event: true,
            sessions: Vec::new(),
        });

        let value = project(&described, &[]);

        check!(
            value["memberOf"]
                == json!({
                    "@id": format!("{}/events/ocean-week", site()),
                    "name": "Ocean Week",
                    "url": format!("{}/events/ocean-week", site()),
                })
        );
        check!(value.get("review") == None);
    }
}
