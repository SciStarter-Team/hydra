//! The links from a project's or an event's page into a finder: each choice
//! it made from a list, linked to what else the finder finds with it.

use sailfish::TemplateOnce;

use super::{events, projects, query::Filter, view::address};
use crate::choice::{ChoiceList, ChoiceValue};

/// A choice, and where the finder's search for it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderLink {
    pub name: String,
    pub path: String,
}

impl FinderLink {
    fn new(finder: &str, value: &ChoiceValue) -> FinderLink {
        FinderLink {
            name: value.name.clone(),
            path: address(finder, &[(choice_param(value.list), value.slug.clone())]),
        }
    }

    /// `value`, one an event picked, in the Event Finder.
    pub fn to_events(value: &ChoiceValue) -> FinderLink {
        FinderLink::new(events::PATH, value)
    }

    /// `value`, one a project picked, in the Project Finder.
    pub fn to_projects(value: &ChoiceValue) -> FinderLink {
        FinderLink::new(projects::PATH, value)
    }

    /// `filter`, named `name`, in the Project Finder.
    pub fn to_filter(filter: Filter, name: &str) -> FinderLink {
        FinderLink {
            name: name.to_owned(),
            path: projects::filter_path(filter),
        }
    }
}

/// The parameter the finders' addresses give a list's values as.
pub fn choice_param(list: ChoiceList) -> &'static str {
    match list {
        ChoiceList::EventFormat => "format",
        ChoiceList::EventVenue => "venue",
        ChoiceList::EventProgram => "program",
        ChoiceList::Topic => "topic",
        ChoiceList::Activity => "activity",
        ChoiceList::Audience => "audience",
        // Which audiences something is for is in no finder's filters; it's
        // asked for only as being for specific audiences at all.
        ChoiceList::AudienceGroup => "audience_group",
    }
}

/// Choices, each linked to the finder, in a sentence's list.
#[derive(TemplateOnce)]
#[template(path = "component/finder_links.stpl.html")]
pub struct FinderLinks<'a> {
    pub links: &'a [FinderLink],
}

#[cfg(test)]
pub(crate) mod tests {
    use assert2::check;

    use super::*;

    fn value(list: ChoiceList, slug: &str, name: &str) -> ChoiceValue {
        ChoiceValue {
            list,
            slug: slug.into(),
            name: name.into(),
            position: 1,
            orrery_id: None,
            deprecated: None,
            age_from: None,
            audience_kind: None,
            other: false,
        }
    }

    pub(crate) fn event_link(list: ChoiceList, slug: &str, name: &str) -> FinderLink {
        FinderLink::to_events(&value(list, slug, name))
    }

    pub(crate) fn project_link(list: ChoiceList, slug: &str, name: &str) -> FinderLink {
        FinderLink::to_projects(&value(list, slug, name))
    }

    #[test]
    fn a_choice_is_linked_to_its_finder() {
        check!(event_link(ChoiceList::EventVenue, "park", "Park").path == "/events?venue=park");
        check!(event_link(ChoiceList::Topic, "birds", "Birds").path == "/events?topic=birds");
        check!(project_link(ChoiceList::Topic, "birds", "Birds").path == "/finder?topic=birds");
        check!(FinderLink::to_filter(Filter::Indoors, "Indoors").path == "/finder?filters=11");
    }

    #[test]
    fn links_are_listed_with_commas() {
        let links = [
            event_link(ChoiceList::Topic, "birds", "Birds"),
            event_link(ChoiceList::Topic, "space", "Astronomy & Space"),
        ];
        let html = FinderLinks { links: &links }.render_once().unwrap();
        check!(
            html.trim()
                == r#"<a href="/events?topic=birds">Birds</a>, <a href="/events?topic=space">Astronomy &amp; Space</a>"#
        );
    }
}
