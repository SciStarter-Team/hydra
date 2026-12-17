//! A project's page as Markdown, for machines that read text rather than
//! HTML: the same facts, in the same words and order as the page shows a
//! visitor who isn't signed in, as orrery's `project::markdown` writes it.
//! The description and the way to get started are the project's rich text,
//! written as Markdown; what staff wrote to begin the way to get started is
//! HTML, which Markdown keeps as it is.

use std::fmt::Write;

use jiff::Timestamp;

use super::{
    detail::{Opening, ProjectDetail},
    linked_platform::PlatformCopy,
    rows::Shown,
};
use crate::{
    audience::DETAILS_LABEL,
    component::detail_page::{
        ReviewForDisplay,
        markdown::{SUFFIX, autolink, destination, inline, link, site},
    },
};

/// Where the page of the project `slug` is as Markdown.
pub fn path(slug: &str) -> String {
    format!("{}{SUFFIX}", super::detail::path(slug))
}

/// The project's page, as of `now`, with the reviews a reader may see, as
/// Markdown.
pub fn page(project: &ProjectDetail, reviews: &[ReviewForDisplay], now: Timestamp) -> String {
    let mut page = String::new();
    // Writing to a String can't fail.
    let _ = write_page(&mut page, project, reviews, now);
    page
}

fn write_page(
    page: &mut String,
    project: &ProjectDetail,
    reviews: &[ReviewForDisplay],
    now: Timestamp,
) -> std::fmt::Result {
    let site = site();

    writeln!(page, "# {}", inline(&project.name))?;
    writeln!(page)?;
    if !project.publish_status.is_published() {
        writeln!(page, "**{}**", project.publish_status.label())?;
        writeln!(page)?;
    }
    if !project.presenter.is_empty() {
        writeln!(page, "Presented by {}", inline(&project.presenter))?;
        writeln!(page)?;
    }
    if !project.image.is_empty() {
        writeln!(page, "![]({})", destination(&project.image))?;
        writeln!(page)?;
        let credit = project.image_credit.as_str();
        if !credit.is_empty() && credit != "null" {
            writeln!(page, "Image: {}", inline(credit))?;
            writeln!(page)?;
        }
    }
    if project.has_ended(now) {
        writeln!(page, "**This project has ended**")?;
        writeln!(page)?;
    }

    // What it is, and how it's taken part in.
    let mut facts: Vec<String> = Vec::new();
    if let Some(note) = project.status_note() {
        facts.push(format!("**Status:** {}", inline(&note)));
    }
    if !project.goal.is_empty() {
        facts.push(format!("**Goal:** {}", inline(&project.goal)));
    }
    if !project.task.is_empty() {
        facts.push(format!("**Task:** {}", inline(&project.task)));
    }
    let place = project.place_lines();
    if !place.is_empty() {
        facts.push(format!("**Where:** {}", inline(&place.join(", "))));
    }
    let note = project.separate_location_note();
    if !note.is_empty() {
        facts.push(format!("**Location notes:** {}", inline(note)));
    }
    let taking_part = &project.taking_part;
    if let Some(how) = taking_part.how() {
        facts.push(format!("**How:** {}", inline(&how)));
    }
    if let Some(setting) = taking_part.setting() {
        facts.push(format!("**Setting:** {setting}"));
    }
    if let Some(when) = taking_part.when() {
        facts.push(format!("**When:** {}", inline(&when)));
    }
    if !taking_part.timing_note.is_empty() {
        facts.push(format!("**Timing:** {}", inline(&taking_part.timing_note)));
    }
    facts.push(format!("**Who:** {}", inline(&project.who.headline())));
    if let Some(note) = project.who.note() {
        facts.push(format!("**{DETAILS_LABEL}:** {}", inline(note)));
    }
    if let Some((label, explanation)) = project.flavour().badge() {
        facts.push(format!("**{}:** {}", inline(label), inline(explanation)));
    }
    if project.is_affiliate {
        facts.push(
            "**SciStarter Affiliate:** Your participation in this project will be recorded and credited in your SciStarter dashboard!".into(),
        );
    }
    if let Some(form) = &project.form {
        facts.push(format!("**Participate:** {}", absolute(&form.href)));
    }
    if let Some(url) = &project.url {
        facts.push(format!("**Visit:** {}", autolink(url)));
    }
    for fact in facts {
        writeln!(page, "- {fact}")?;
    }

    let description = crate::rich_text::markdown(&project.description);
    if !description.is_empty() {
        writeln!(page)?;
        writeln!(page, "## Details")?;
        writeln!(page)?;
        writeln!(page, "{description}")?;
    }

    if project.has_getting_started() {
        writeln!(page)?;
        writeln!(page, "## How to get started")?;
        match project.opening(false) {
            Opening::Written(written) => {
                writeln!(page)?;
                writeln!(page, "{}", written.trim())?;
            }
            Opening::Hosted => {
                writeln!(page)?;
                writeln!(
                    page,
                    "Good news! This is a SciStarter Affiliate project. You can earn credit in your [SciStarter Dashboard]({}) for your participation.",
                    destination(&format!("{site}/dashboard"))
                )?;
                writeln!(page)?;
                writeln!(
                    page,
                    "To participate in this project, you need to sign up or log in to SciStarter. Your free account also enables your participation to be credited on your SciStarter Dashboard."
                )?;
                writeln!(page)?;
                writeln!(
                    page,
                    "Click the **Participate** button on this page to submit your data."
                )?;
            }
            Opening::Platform(platform) => {
                let label = platform.label();
                writeln!(page)?;
                if project.name.trim() != label {
                    write!(page, "{} is hosted on {label}. ", inline(&project.name))?;
                }
                writeln!(
                    page,
                    "Connect once to credit contributions to this project on your SciStarter Dashboard."
                )?;
                writeln!(page)?;
                writeln!(
                    page,
                    "1. [Log in or sign up on SciStarter]({})",
                    destination(&format!(
                        "{site}/login?next={}",
                        urlencoding::encode(&project.path())
                    ))
                )?;
                writeln!(
                    page,
                    "2. [Log in or sign up on {label}]({})",
                    destination(platform.sign_in_url())
                )?;
                writeln!(
                    page,
                    "3. Enter your {label} username on this project's page"
                )?;
                if let Some(hint) = platform.username_hint() {
                    writeln!(page)?;
                    writeln!(page, "{}", inline(hint))?;
                }
                writeln!(page)?;
                writeln!(
                    page,
                    "Only {}s {} after connecting can be credited.",
                    platform.contribution(),
                    platform.contributed()
                )?;
            }
            Opening::Affiliate => {
                writeln!(page)?;
                writeln!(
                    page,
                    "Good news! This is a SciStarter Affiliate project. You can earn credit in your SciStarter Dashboard for your participation."
                )?;
                writeln!(page)?;
                writeln!(
                    page,
                    "Click the \"Visit\" button on this page. You will be directed to the project's website or app and invited to create a project account there. **Use the same email address (*case sensitive!*) you used to create your SciStarter account to join this project.**"
                )?;
            }
            Opening::Plain => {}
        }
        let how_to_join = crate::rich_text::markdown(&project.how_to_join);
        if !how_to_join.is_empty() {
            writeln!(page)?;
            writeln!(page, "{how_to_join}")?;
        }
    }

    for group in project.groups(false, now) {
        writeln!(page)?;
        writeln!(page, "## {}", group.section.heading())?;
        writeln!(page)?;
        for row in group.rows {
            let label = inline(row.label);
            match &row.value {
                Shown::Text(text) | Shown::LastChanged(text) => {
                    writeln!(page, "- **{label}:** {}", inline(text))?
                }
                Shown::Prose { markdown, .. } => writeln!(
                    page,
                    "- **{label}:** {}",
                    markdown.split_whitespace().collect::<Vec<_>>().join(" ")
                )?,
                Shown::Links(links) | Shown::Chips(links) => writeln!(
                    page,
                    "- **{label}:** {}",
                    links.iter().map(link).collect::<Vec<_>>().join(", ")
                )?,
                Shown::List(links) => {
                    writeln!(page, "- **{label}:**")?;
                    for each in links {
                        writeln!(page, "  - {}", link(each))?;
                    }
                }
                Shown::Address(url) => writeln!(page, "- **{label}:** {}", autolink(url))?,
            }
        }
    }

    writeln!(page)?;
    writeln!(page, "## Reviews ({})", reviews.len())?;
    for review in reviews {
        writeln!(page)?;
        for line in review.text.trim().lines() {
            writeln!(page, "> {line}")?;
        }
        writeln!(page)?;
        writeln!(page, "— {}, {}", inline(&review.author), review.day())?;
    }

    writeln!(page)?;
    writeln!(page, "---")?;
    writeln!(page)?;
    writeln!(page, "Project page: {}", autolink(&project.page_url()))?;
    Ok(())
}

/// An address on the site, or elsewhere, as an absolute link.
fn absolute(href: &str) -> String {
    if href.starts_with('/') {
        autolink(&format!("{}{href}", site()))
    } else {
        autolink(href)
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use common::timestring::TimeString;

    use super::*;
    use crate::project::detail::tests::{at, hosted_form, inspector};

    /// The larger project and the events people take part in it at, those
    /// not over, are rows among the others, as its page has them; nothing is
    /// said of the larger project under its title.
    #[test]
    fn its_related_projects_and_events_are_rows() {
        use crate::component::detail_page::events::tests::listed;

        let mut project = inspector();
        project.part_of = Some(crate::component::detail_page::parent::Parent {
            name: "Umbrella".into(),
            path: "/projects/umbrella".into(),
            is_event: false,
            sessions: Vec::new(),
        });
        project.events = vec![listed("Lately", Some(20)), listed("Soon", Some(26))];
        let site = site();
        let markdown = page(&project, &[], at("2026-11-24T12:00:00Z"));

        check!(!markdown.contains("Part of"));
        check!(!markdown.contains("## Events with"));
        check!(markdown.contains(&format!(
            "- **Related citizen science project:**\n  - [Umbrella](<{site}/projects/umbrella>)\n"
        )));
        check!(markdown.contains(&format!(
            "- **Related event:**\n  - [Soon](<{site}/events/soon>)\n"
        )));
        check!(!markdown.contains("Lately"));
    }

    fn review() -> ReviewForDisplay {
        ReviewForDisplay {
            user_id: ulid::Ulid::nil().to_string(),
            author: "stargazer".into(),
            public: true,
            user_image: String::new(),
            text: "A very useful project.".into(),
            when: TimeString::from(at("2026-11-11T12:00:00Z")),
        }
    }

    #[test]
    fn the_page_reads_as_markdown() {
        let markdown = page(&inspector(), &[review()], at("2026-11-25T12:00:00Z"));
        let site = site();

        check!(
            markdown
                == format!(
                    "\
# Artifact InSPECtor

Presented by NASA

![](<https://media.scistarter.org/inspector.png>)

- **Goal:** Help train a computer model to detect artifacts in space telescope data
- **Task:** Review telescope data and flag artifacts
- **Where:** Global, anywhere on the planet
- **Who:** Ages 18 and older
- **SciStarter Affiliate:** Your participation in this project will be recorded and credited in your SciStarter dashboard!
- **Visit:** [https://www.zooniverse.org/projects/inspector](<https://www.zooniverse.org/projects/inspector>)

## Details

Telescope images often contain false features.

## How to get started

Artifact InSPECtor is hosted on Zooniverse. Connect once to credit contributions to this project on your SciStarter Dashboard.

1. [Log in or sign up on SciStarter](<{site}/login?next=%2Fprojects%2Fartifact-inspector>)
2. [Log in or sign up on Zooniverse](<https://www.zooniverse.org/>)
3. Enter your Zooniverse username on this project's page

{hint}

Only classifications made after connecting can be credited.

## What you'll need

- **How long each time:** Fifteen minutes
- **Materials and instruments:** An internet-connected computer, tablet, or smartphone

## Learn more

- **Project webpage:** [Artifact InSPECtor](<https://www.zooniverse.org/projects/inspector>)
- **How-to video:** [How to do Artifact InSPECtor](<https://example.org/video>)

## Find more like this

- **Topics:** [Physics](<{site}/finder?topic=physics>), [Astronomy & Space](<{site}/finder?topic=astronomy-space>)
- **Tags:** [nasa](<{site}/finder?tag=nasa>), [universe](<{site}/finder?tag=universe>)

## About this listing

- **Last updated:** September 30, 2026

## Reviews (1)

> A very useful project.

— stargazer, November 11, 2026

---

Project page: [{site}/projects/artifact-inspector](<{site}/projects/artifact-inspector>)
",
                    hint = inline(
                        common::linked_platform::LinkedPlatform::Zooniverse
                            .username_hint()
                            .unwrap()
                    ),
                )
        );
    }

    #[test]
    fn how_and_when_people_take_part_are_facts() {
        use crate::project::where_and_how::{Months, Outside, TakingPart, Ways, When};

        let mut project = inspector();
        project.taking_part = TakingPart {
            ways: Ways {
                at_home: true,
                outdoors: true,
                outside: Some(Outside::Yes),
                ..Ways::default()
            },
            when: Some(When::Season),
            months: Months::of([11, 12, 1, 2]),
            timing_note: "Best at dusk".into(),
            ..TakingPart::default()
        };
        let md = page(&project, &[], at("2026-11-24T12:00:00Z"));
        check!(md.contains("**How:** At home or outdoors on your own\n- **Setting:** Outdoors\n"));
        check!(md.contains("**When:** In season, November to February"));
        check!(md.contains("**Timing:** Best at dusk"));

        check!(!page(&inspector(), &[], at("2026-11-24T12:00:00Z")).contains("**How:**"));
    }

    #[test]
    fn a_hosted_project_offers_its_form() {
        let mut project = inspector();
        project.platform = None;
        project.form = Some(hosted_form());
        let site = site();

        let markdown = page(&project, &[], at("2026-11-25T12:00:00Z"));

        check!(markdown.contains(&format!(
            "- **Participate:** [{site}/form/inspector](<{site}/form/inspector>)\n"
        )));
        check!(markdown.contains("Click the **Participate** button on this page"));
        check!(markdown.contains("## Reviews (0)\n\n---"));
    }

    #[test]
    fn a_place_at_an_address_is_written_whole_with_its_notes() {
        let mut project = inspector();
        project.location = crate::project::location::Where::At {
            address: "Leiden".into(),
        };
        project.address = crate::component::detail_page::address::Address {
            street: "Rapenburg 73".into(),
            city: "Leiden".into(),
            country: "The Netherlands".into(),
            ..Default::default()
        };
        project.location_note = "Meet at the gate.".into();
        project.publish_status = crate::component::detail_page::PublishStatus::NotYetPublished;

        let markdown = page(&project, &[], at("2026-11-25T12:00:00Z"));

        check!(markdown.contains("\n**Not yet published**\n"));
        check!(markdown.contains(
            "- **Where:** Rapenburg 73, Leiden, The Netherlands\n- **Location notes:** Meet at the gate.\n"
        ));
    }

    #[test]
    fn a_project_that_has_ended_says_so() {
        let mut project = inspector();
        project.end = Some(at("2026-11-01T00:00:00Z"));

        let markdown = page(&project, &[], at("2026-11-25T12:00:00Z"));

        check!(markdown.contains("\n**This project has ended**\n"));
    }
}
