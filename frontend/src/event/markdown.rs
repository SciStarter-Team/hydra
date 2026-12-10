//! An event's page as Markdown, for machines that read text rather than
//! HTML: the same facts, in the same words and order as the page, with its
//! times written on the event's own clocks (no script rewrites them here),
//! as orrery's `event::markdown` writes it. The description and the way to
//! participate are the organizer's rich text, written as Markdown.

use std::fmt::Write;

use jiff::Timestamp;

use super::{
    detail::{Action, EventDetail, Place},
    session::{Session, iso_time},
};
use crate::{
    add::words::webpage_label,
    audience::DETAILS_LABEL,
    choice::ChoiceList,
    component::detail_page::{
        events,
        markdown::{SUFFIX, autolink, destination, finder_links, inline, site, site_link},
    },
    rewrite::Described,
    search::link::FinderLink,
};

/// Where the page of the event `slug` is as Markdown.
pub fn path(slug: &str) -> String {
    format!("{}{SUFFIX}", super::detail::path(slug))
}

/// Where session `index` (its place among the event's sessions, earliest
/// first) of the event `slug` is as an iCalendar file.
pub fn calendar_path(slug: &str, index: usize) -> String {
    format!("{}/calendar/{index}", super::detail::path(slug))
}

/// The event's page, as of `now`, as Markdown.
pub fn page(event: &EventDetail, now: Timestamp) -> String {
    let mut page = String::new();
    // Writing to a String can't fail.
    let _ = write_page(&mut page, event, now);
    page
}

fn write_page(page: &mut String, event: &EventDetail, now: Timestamp) -> std::fmt::Result {
    let zone = event.zone.as_ref();
    let action = event.action(now);
    let site = site();

    writeln!(page, "# {}", inline(&event.name))?;
    writeln!(page)?;
    if let Some(parent) = &event.part_of {
        writeln!(page, "Part of {}", site_link(&parent.name, &parent.path))?;
        writeln!(page)?;
    }
    if !event.publish_status.is_published() {
        writeln!(page, "**{}**", event.publish_status.label())?;
        writeln!(page)?;
    }
    if !event.presenter.is_empty() {
        writeln!(page, "Presented by {}", inline(&event.presenter))?;
        writeln!(page)?;
    }
    if !event.image.is_empty() {
        writeln!(page, "![]({})", destination(&event.image))?;
        writeln!(page)?;
        let credit = event.image_credit.as_str();
        if !credit.is_empty() && credit != "null" {
            writeln!(page, "Image: {}", inline(credit))?;
            writeln!(page)?;
        }
    }

    // When and where, and how to go.
    let session_line = |session: &Session| {
        let ended = if session.is_over(now) { " (ended)" } else { "" };
        let end = session
            .given_end()
            .map(|end| format!(" to {}", iso_time(end, zone)))
            .unwrap_or_default();
        format!(
            "{}{ended} ({}{end})",
            session.text(zone),
            iso_time(session.begin, zone)
        )
    };
    // How to attend, which the page says over the name.
    if let Some(attendance) = event.attendance() {
        writeln!(page, "- **How to attend:** {}", attendance.label())?;
    }
    match event.listed_sessions(now).as_slice() {
        [] => {}
        [session] => writeln!(page, "- **When:** {}", session_line(session))?,
        sessions => {
            writeln!(page, "- **When:**")?;
            for session in sessions {
                writeln!(page, "  - {}", session_line(session))?;
            }
        }
    }

    let place = match &event.place {
        Place::Unstated => String::new(),
        Place::Virtual => Place::VIRTUAL.into(),
        Place::Anywhere => "Anywhere on the planet".into(),
        Place::Area { label, .. } => inline(label),
        Place::Venue { also_online, .. } => {
            let mut venue = inline(&event.location_line());
            if *also_online {
                venue.push_str(". Also virtual");
            }
            venue
        }
    };
    if !place.is_empty() {
        writeln!(page, "- **Where:** {place}")?;
    }
    let note = event.separate_location_note();
    if !note.is_empty() {
        writeln!(page, "- **Location notes:** {}", inline(note))?;
    }

    writeln!(page, "- **Who:** {}", inline(&event.who.headline()))?;
    if let Some(note) = event.who.note() {
        writeln!(page, "- **{DETAILS_LABEL}:** {}", inline(note))?;
    }

    if let Some(admission) = event.admission.text() {
        writeln!(page, "- **Admission:** {}", inline(&admission))?;
    }
    if let Some(registration) = event.registration.registration {
        writeln!(page, "- **Registration:** {}", registration.status())?;
    }
    if let Some(action) = action
        && let Some(url) = event.action_url(action)
    {
        writeln!(page, "- **{}:** {}", action.label(), autolink(url))?;
    }

    let upcoming: Vec<_> = event.upcoming_sessions(now).collect();
    match upcoming.as_slice() {
        [] => {}
        [(index, _)] => writeln!(
            page,
            "- **Add to calendar:** [iCalendar file]({site}{})",
            calendar_path(&event.slug, *index)
        )?,
        sessions => {
            writeln!(page, "- **Add to calendar:**")?;
            for (index, session) in sessions {
                writeln!(
                    page,
                    "  - [{}]({site}{}) (iCalendar file)",
                    session.first_day_text(zone),
                    calendar_path(&event.slug, *index)
                )?;
            }
        }
    }

    // What it is.
    let description = event.description_markdown.trim();
    if !description.is_empty() {
        writeln!(page)?;
        writeln!(page, "## Details")?;
        writeln!(page)?;
        writeln!(page, "{description}")?;
    }

    // As the page has them: in the order the form asks them.
    let mut rows: Vec<String> = Vec::new();
    let choices = |list: ChoiceList, links: &[FinderLink], rows: &mut Vec<String>| {
        if !links.is_empty() {
            rows.push(format!("**{}:** {}", list.heading(), finder_links(links)));
        }
    };
    choices(ChoiceList::EventVenue, &event.venues, &mut rows);
    choices(ChoiceList::Topic, &event.topics, &mut rows);
    choices(ChoiceList::EventFormat, &event.formats, &mut rows);
    choices(ChoiceList::EventProgram, &event.programs, &mut rows);
    if !event.projects.is_empty() {
        rows.push(format!(
            "**Take part through:** {}",
            event
                .projects
                .iter()
                .map(|project| site_link(&project.name, &project.path))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !event.parts.is_empty() {
        rows.push(format!(
            "**Events in it:** {}",
            events::markdown_links(&event.parts, now)
        ));
    }
    if !event.tags.is_empty() {
        rows.push(format!("**Tags:** {}", inline(&event.tags.join(", "))));
    }
    if let Some(url) = event
        .url
        .as_deref()
        .filter(|_| action != Some(Action::LearnMore))
    {
        rows.push(format!(
            "**{}:** {}",
            webpage_label(Described::Event),
            autolink(url)
        ));
    }
    if let Some(url) = event
        .ticket_url()
        .filter(|_| action != Some(Action::Register))
    {
        rows.push(format!("**Registration link:** {}", autolink(url)));
    }
    if let Some((label, link)) = &event.outcomes {
        rows.push(format!(
            "**Outcomes:** [{}]({})",
            inline(label),
            destination(link)
        ));
    }
    if !rows.is_empty() {
        writeln!(page)?;
        writeln!(page, "## More about the event")?;
        writeln!(page)?;
        for row in rows {
            writeln!(page, "- {row}")?;
        }
    }

    writeln!(page)?;
    writeln!(page, "---")?;
    writeln!(page)?;
    writeln!(page, "Event page: {}", autolink(&event.page_url()))?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use assert2::check;
    use jiff::tz::TimeZone;

    use super::*;
    use crate::audience::{Audience, Who, tests::bands};
    use crate::component::detail_page::{address::Address, parent::Parent};
    use crate::event::{
        admission::Admission,
        detail::{Point, tests::hike},
        registration::Registration,
        session::tests::{at, session},
    };
    use crate::search::link::tests::event_link;

    /// The beach hike as Darlene's mockup has it, in Calverton's zone.
    pub(crate) fn beach_hike() -> EventDetail {
        let mut event = hike();
        event.name = "Beach Hike: Citizen Science".into();
        event.slug = "beach-hike-citizen-science".into();
        event.image = "https://media.scistarter.org/hike.jpg".into();
        event.zone = Some(TimeZone::get("America/New_York").unwrap());
        event.presenter = "NYS Parks Long Island Environmental Education".into();
        event.description = "Join a beach hike.\n\nThe program is *free*.".into();
        event.description_markdown = event.description.clone();
        event.place = Place::Venue {
            address: Address {
                name: "Wildwood State Park".into(),
                street: "1368 Sound Avenue".into(),
                city: "Calverton".into(),
                state: "New York".into(),
                zip: "11933".into(),
                country: "United States".into(),
            },
            point: Some(Point {
                latitude: 40.96,
                longitude: -72.8,
            }),
            also_online: false,
        };
        event.location_note = "Be prepared to walk two miles on sand.".into();
        event.who = Who {
            audience: Audience {
                specific: false,
                groups: Vec::new(),
                ages: bands().from(18),
                details: "Hikers must be able to walk two miles.".into(),
            },
            bands: bands(),
        };
        event.admission.admission = Some(Admission::Free);
        event.registration.registration = Some(Registration::Required);
        event.registration.ticket_url = "https://example.org/tickets".into();
        event.topics = vec![
            event_link(ChoiceList::Topic, "ocean", "Ocean"),
            event_link(ChoiceList::Topic, "animals", "Animals"),
        ];
        event.tags = vec!["beach survey".into(), "marine_debris".into()];
        event
    }

    /// The larger event the beach hike may be part of.
    fn ocean_week() -> Parent {
        Parent {
            name: "Ocean Week".into(),
            path: "/events/ocean-week".into(),
            is_event: true,
        }
    }

    #[test]
    fn the_page_reads_as_markdown() {
        let markdown = page(&beach_hike(), at("2026-11-24T12:00:00Z"));
        let site = site();

        check!(
            markdown
                == format!(
                    "\
# Beach Hike: Citizen Science

Presented by NYS Parks Long Island Environmental Education

![](<https://media.scistarter.org/hike.jpg>)

- **How to attend:** In person
- **When:** Wednesday, November 25, 2026, 11:30 AM – 12:30 PM EST (2026-11-25T11:30:00-05:00 to 2026-11-25T12:30:00-05:00)
- **Where:** Wildwood State Park, 1368 Sound Avenue, Calverton, New York 11933, United States
- **Location notes:** Be prepared to walk two miles on sand.
- **Who:** Ages 18 and older
- **Audience details:** Hikers must be able to walk two miles.
- **Admission:** Free
- **Registration:** Registration required
- **Register:** [https://example.org/tickets](<https://example.org/tickets>)
- **Add to calendar:** [iCalendar file]({site}/events/beach-hike-citizen-science/calendar/0)

## Details

Join a beach hike.

The program is *free*.

## More about the event

- **Topics:** [Ocean](<{site}/events?topic=ocean>), [Animals](<{site}/events?topic=animals>)
- **Tags:** beach survey, marine\\_debris

---

Event page: [{site}/events/beach-hike-citizen-science](<{site}/events/beach-hike-citizen-science>)
"
                )
        );
    }

    #[test]
    fn an_event_of_several_sessions_lists_those_still_to_end() {
        let mut event = beach_hike();
        event
            .sessions
            .push(session("2026-12-02T16:30:00Z", "2026-12-02T17:30:00Z"));
        event
            .sessions
            .push(session("2026-12-09T16:30:00Z", "2026-12-09T17:30:00Z"));
        let markdown = page(&event, at("2026-11-26T12:00:00Z"));

        check!(!markdown.contains("November 25"));
        check!(
            markdown.contains(
                "- **When:**\n  - Wednesday, December 2, 2026, 11:30 AM – 12:30 PM EST ("
            )
        );
        check!(markdown.contains("- **Add to calendar:**\n  - [Wednesday, December 2, 2026]("));
    }

    #[test]
    fn an_event_that_is_over_lists_its_last_session_as_ended() {
        let markdown = page(&beach_hike(), at("2026-11-26T12:00:00Z"));

        check!(markdown.contains("12:30 PM EST (ended) ("));
        check!(!markdown.contains("Add to calendar"));
    }

    #[test]
    fn the_larger_event_is_named_under_its_title_at_its_whole_address() {
        let mut event = beach_hike();
        event.part_of = Some(ocean_week());
        let site = site();

        let markdown = page(&event, at("2026-11-24T12:00:00Z"));

        check!(markdown.starts_with(&format!(
            "# Beach Hike: Citizen Science\n\nPart of [Ocean Week](<{site}/events/ocean-week>)\n\n"
        )));
        check!(!markdown.contains("**Part of:**"));
    }

    #[test]
    fn its_projects_and_own_events_are_links_to_their_pages() {
        let mut event = beach_hike();
        event.projects = vec![crate::event::detail::LinkedProject {
            name: "Land Cover".into(),
            path: "/projects/land-cover".into(),
            picture: None,
            goal: String::new(),
        }];
        event.parts = vec![
            crate::component::detail_page::events::tests::listed("Lately", Some(20)),
            crate::component::detail_page::events::tests::listed("Soon", Some(26)),
        ];
        let site = site();

        let markdown = page(&event, at("2026-11-24T12:00:00Z"));

        check!(markdown.contains(&format!(
            "- **Take part through:** [Land Cover](<{site}/projects/land-cover>)\n"
        )));
        check!(markdown.contains(&format!(
            "- **Events in it:** [Soon](<{site}/events/soon>), [Lately](<{site}/events/lately>)\n"
        )));
    }

    #[test]
    fn the_rows_come_in_the_order_the_form_asks_them() {
        let mut event = beach_hike();
        event.formats = vec![event_link(ChoiceList::EventFormat, "talk", "Talk")];
        event.venues = vec![event_link(ChoiceList::EventVenue, "park", "Park")];
        event.programs = vec![event_link(
            ChoiceList::EventProgram,
            "citizen-science-month",
            "Citizen Science Month",
        )];
        event.projects = vec![crate::event::detail::LinkedProject {
            name: "Land Cover".into(),
            path: "/projects/land-cover".into(),
            picture: None,
            goal: String::new(),
        }];
        event.parts = vec![crate::component::detail_page::events::tests::listed(
            "Soon",
            Some(26),
        )];

        let markdown = page(&event, at("2026-11-24T12:00:00Z"));
        let at = |row: &str| markdown.find(row).unwrap();

        check!(at("**Kind of venue:**") < at("**Topics:**"));
        check!(at("**Topics:**") < at("**Event format:**"));
        check!(at("**Event format:**") < at("**Featured events & programs:**"));
        check!(at("**Featured events & programs:**") < at("**Take part through:**"));
        check!(at("**Take part through:**") < at("**Events in it:**"));
        check!(at("**Events in it:**") < at("**Tags:**"));
    }
}
