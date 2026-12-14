//! What else on SciStarter a page links as related to what it's about: the
//! projects and the events that belong with it, a row of linked names each
//! among the page's other details, and nothing when there are none. As
//! orrery's `detail::linked` has it.
//!
//! An event's related projects are those people take part in it through;
//! its related events, the larger event it's part of and the events part of
//! it. A project's related projects are the larger project it's part of and
//! those it's connected to; its related events, the larger event it's part
//! of and the events people take part in it at. Events are related only
//! until they're over: a page about joining something has nothing to offer
//! in one that's done.

use jiff::Timestamp;
use sailfish::TemplateOnce;

use super::{
    events::{self, ListedEvent},
    link::Link,
    parent::Parent,
};
use crate::{event::detail::LinkedProject, project::detail::Linked};

/// The projects and the events related to a page's subject, in the order
/// the page lists them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Related {
    pub projects: Vec<Link>,
    pub events: Vec<Link>,
}

impl Related {
    /// An event's: the projects it names (`projects`), in the order they
    /// were picked; the larger event it's part of (`part_of`), then the
    /// events part of it (`parts`), those that aren't over at `now`.
    pub fn of_event(
        projects: &[LinkedProject],
        part_of: Option<&Parent>,
        parts: &[ListedEvent],
        now: Timestamp,
    ) -> Related {
        let mut related = Related {
            projects: projects
                .iter()
                .map(|project| Link::site(&project.name, &project.path))
                .collect(),
            events: Vec::new(),
        };
        related.add_parent(part_of, now);
        related.add_events(parts, now);
        related
    }

    /// A project's: the larger project or event it's part of (`part_of`);
    /// the projects it's connected to (`connected`); and the events people
    /// take part in it at (`events`), those that aren't over at `now`.
    pub fn of_project(
        part_of: Option<&Parent>,
        connected: &[Linked],
        events: &[ListedEvent],
        now: Timestamp,
    ) -> Related {
        let mut related = Related::default();
        related.add_parent(part_of, now);
        related.projects.extend(
            connected
                .iter()
                .map(|project| Link::site(&project.name, &project.path)),
        );
        related.add_events(events, now);
        related
    }

    /// The larger event or project a page is part of, first among its kind;
    /// an event only while it isn't over.
    fn add_parent(&mut self, parent: Option<&Parent>, now: Timestamp) {
        let Some(parent) = parent else {
            return;
        };
        let link = Link::site(&parent.name, &parent.path);
        if !parent.is_event {
            self.projects.push(link);
        } else if parent.is_on(now) {
            self.events.push(link);
        }
    }

    /// Those of `listed` that aren't over at `now`, soonest first, those
    /// that never gave their dates last.
    fn add_events(&mut self, listed: &[ListedEvent], now: Timestamp) {
        self.events.extend(
            events::coming(listed, now)
                .into_iter()
                .map(|event| Link::site(&event.name, &event.path)),
        );
    }

    /// The rows a page shows them in, each its label and its links: the
    /// projects, then the events, each only when there are any, and named
    /// in the singular for one.
    pub fn rows(&self) -> impl Iterator<Item = (&'static str, &[Link])> {
        [
            (
                (
                    "Related citizen science project",
                    "Related citizen science projects",
                ),
                self.projects.as_slice(),
            ),
            (("Related event", "Related events"), self.events.as_slice()),
        ]
        .into_iter()
        .filter(|(_, links)| !links.is_empty())
        .map(|((one, many), links)| (if links.len() == 1 { one } else { many }, links))
    }
}

/// [`Related`]'s rows, among a page's other rows of details
/// (`detail__rows`): each label over, or beside, its links, a line each.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_related.stpl.html")]
pub struct RelatedRows<'a> {
    pub related: &'a Related,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::component::detail_page::events::tests::{at, listed};
    use crate::component::detail_page::link::To;
    use crate::event::session::Session;
    use assert2::check;

    fn parent(name: &str, is_event: bool, ends: Option<&str>) -> Parent {
        let kind = if is_event { "events" } else { "projects" };
        Parent {
            name: name.into(),
            path: format!("/{kind}/{}", name.to_lowercase()),
            is_event,
            sessions: ends
                .map(|end| Session {
                    begin: at(end) - jiff::SignedDuration::from_hours(2),
                    end: at(end),
                })
                .into_iter()
                .collect(),
        }
    }

    fn texts(links: &[Link]) -> Vec<&str> {
        links.iter().map(|link| link.text.as_str()).collect()
    }

    fn labels(related: &Related) -> Vec<&'static str> {
        related.rows().map(|(label, _)| label).collect()
    }

    #[test]
    fn an_events_related_events_are_its_larger_event_then_its_own_not_over() {
        let now = at("2026-11-15T12:00:00Z");
        let parts = [
            listed("Lately", Some(1)),
            listed("Later", Some(28)),
            listed("Undated", None),
            listed("Soon", Some(20)),
        ];
        let related = Related::of_event(
            &[LinkedProject {
                name: "Land Cover".into(),
                path: "/projects/land-cover".into(),
            }],
            Some(&parent("Campaign", true, Some("2027-05-31T16:00:00Z"))),
            &parts,
            now,
        );

        check!(texts(&related.projects) == ["Land Cover"]);
        check!(texts(&related.events) == ["Campaign", "Soon", "Later", "Undated"]);
        check!(labels(&related) == ["Related citizen science project", "Related events"]);
    }

    #[test]
    fn a_larger_event_thats_over_isnt_related_but_an_undated_one_is() {
        let now = at("2026-12-11T12:00:00Z");
        let over = Related::of_event(
            &[],
            Some(&parent("Campaign", true, Some("2026-01-01T00:00:00Z"))),
            &[],
            now,
        );
        check!(over == Related::default());
        check!(over.rows().count() == 0);

        let undated = Related::of_event(&[], Some(&parent("Campaign", true, None)), &[], now);
        check!(texts(&undated.events) == ["Campaign"]);
    }

    #[test]
    fn a_projects_larger_project_comes_before_those_its_connected_to() {
        let related = Related::of_project(
            Some(&parent("Umbrella", false, None)),
            &[Linked {
                name: "Sibling".into(),
                path: "/projects/sibling".into(),
            }],
            &[listed("Soon", Some(20)), listed("Lately", Some(1))],
            at("2026-11-15T12:00:00Z"),
        );

        check!(texts(&related.projects) == ["Umbrella", "Sibling"]);
        check!(related.projects[0].to == Some(To::Site("/projects/umbrella".into())));
        check!(texts(&related.events) == ["Soon"]);
        check!(labels(&related) == ["Related citizen science projects", "Related event"]);
    }

    #[test]
    fn a_projects_larger_event_comes_first_among_its_events() {
        let related = Related::of_project(
            Some(&parent("Ocean Week", true, Some("2026-11-30T16:00:00Z"))),
            &[],
            &[listed("Soon", Some(20))],
            at("2026-11-15T12:00:00Z"),
        );

        check!(related.projects.is_empty());
        check!(texts(&related.events) == ["Ocean Week", "Soon"]);
        check!(labels(&related) == ["Related events"]);
    }

    #[test]
    fn the_rows_list_each_link_by_name() {
        let related = Related {
            projects: vec![Link::site("Land & Sea", "/projects/land-sea")],
            events: Vec::new(),
        };
        let html = RelatedRows { related: &related }.render_once().unwrap();

        check!(html.contains("<dt>Related citizen science project</dt>"));
        check!(html.contains(
            r#"<dd><ul><li><a href="/projects/land-sea">Land &amp; Sea</a></li></ul></dd>"#
        ));
        check!(!html.contains("Related event"));
    }
}
