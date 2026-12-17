//! A link on a project's or an event's page, or a name with nowhere to go
//! (orrery's `detail::Link`), and the row of chips their choices and tags
//! are shown as.

use sailfish::TemplateOnce;

use crate::search::link::FinderLink;

/// A link, or a name with nowhere to go.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub text: String,
    pub to: Option<To>,
}

impl Link {
    pub fn site(text: &str, path: &str) -> Link {
        Link {
            text: text.to_owned(),
            to: Some(To::Site(path.to_owned())),
        }
    }

    pub fn elsewhere(text: &str, url: &str) -> Link {
        Link {
            text: text.to_owned(),
            to: Some(To::Elsewhere(url.to_owned())),
        }
    }

    /// Choices, each a link to what the finder finds with it.
    pub fn in_finder(links: &[FinderLink]) -> Vec<Link> {
        links
            .iter()
            .map(|link| Link::site(&link.name, &link.path))
            .collect()
    }

    /// Tags, each a link to what a finder finds with it, as `to` gives
    /// it: [`FinderLink::tag_to_projects`] or
    /// [`FinderLink::tag_to_events`].
    pub fn tags(tags: &[String], to: fn(&str) -> FinderLink) -> Vec<Link> {
        tags.iter()
            .map(|tag| {
                let link = to(tag);
                Link::site(&link.name, &link.path)
            })
            .collect()
    }
}

/// Where a link goes.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    /// A page on this site, by its path, opened in place.
    Site(String),

    /// A page elsewhere, opened in a new tab.
    Elsewhere(String),

    /// The project's own site, opened in a new tab: following it counts as
    /// a visit to the project.
    Visit(String),

    /// A file, to download.
    Download(String),
}

/// A row's chips (Darlene, Dec 2026): links as the design guide's small
/// buttons, and names that go nowhere as quieter chips of the same size.
#[derive(TemplateOnce)]
#[template(path = "component/chips.stpl.html")]
pub struct Chips<'a> {
    pub chips: &'a [Link],
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::{choice::ChoiceList, search::link::tests::event_link};

    #[test]
    fn choices_and_tags_are_buttons_into_the_finder_and_names_are_quieter() {
        let mut chips =
            Link::in_finder(&[event_link(ChoiceList::Topic, "space", "Astronomy & Space")]);
        chips.extend(Link::tags(
            &["bees & wasps".into()],
            FinderLink::tag_to_events,
        ));
        chips.push(Link {
            text: "night".into(),
            to: None,
        });
        let html = Chips { chips: &chips }.render_once().unwrap();
        check!(
            html.trim()
                == r#"<ul class="detail__chips"><li><a class="detail__small-button" href="/events?topic=space">Astronomy &amp; Space</a></li><li><a class="detail__small-button" href="/events?tag=bees%20%26%20wasps">bees &amp; wasps</a></li><li><span class="detail__tag">night</span></li></ul>"#
        );
    }
}
