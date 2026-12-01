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
};
use crate::component::detail_page::{
    ReviewForDisplay,
    markdown::{SUFFIX, autolink, destination, inline, site},
};
use crate::search::projects::finder_link;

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
    let place = project.location.label();
    if !place.is_empty() {
        facts.push(format!("**Where:** {}", inline(place)));
    }
    let flavour = project.flavour();
    facts.push(format!(
        "**{}:** {}",
        inline(flavour.label()),
        inline(flavour.explanation())
    ));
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
        writeln!(page, "## Description")?;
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

    let rows = rows(project);
    if !rows.is_empty() {
        writeln!(page)?;
        writeln!(page, "## More about the project")?;
        writeln!(page)?;
        for row in rows {
            writeln!(page, "- {row}")?;
        }
    }

    writeln!(page)?;
    writeln!(page, "## Reviews ({})", reviews.len())?;
    for review in reviews {
        writeln!(page)?;
        for line in review.text.trim().lines() {
            writeln!(page, "> {}", inline(line))?;
        }
        writeln!(page)?;
        writeln!(page, "— {}, {}", inline(&review.user_handle), review.day())?;
    }

    writeln!(page)?;
    writeln!(page, "---")?;
    writeln!(page)?;
    writeln!(page, "Project page: {}", autolink(&project.page_url()))?;
    Ok(())
}

/// The page's rows of details, each as a line of Markdown.
fn rows(project: &ProjectDetail) -> Vec<String> {
    let site = site();
    let mut rows: Vec<String> = Vec::new();
    let link = |label: &str, url: &str| format!("[{}]({})", inline(label), destination(url));
    let finder = |key: &str, names: &[String]| {
        names
            .iter()
            .map(|name| link(name, &format!("{site}{}", finder_link(key, name))))
            .collect::<Vec<_>>()
            .join(", ")
    };

    if let Some((label, url)) = &project.outcomes {
        rows.push(format!("**Outcomes:** {}", link(label, url)));
    }
    if !project.resources.is_empty() {
        let resources: Vec<String> = project
            .resources
            .iter()
            .map(|file| link(&file.name, &file.url))
            .collect();
        rows.push(format!("**Resources:** {}", resources.join(", ")));
    }
    if let (Some((_, url)), Some(text)) = (&project.video, project.video_text()) {
        rows.push(format!("**How-to video:** {}", link(&text, url)));
    }
    if !project.social.is_empty() {
        let social: Vec<String> = project
            .social
            .iter()
            .map(|social| link(social.network, &social.url))
            .collect();
        rows.push(format!("**Social media:** {}", social.join(", ")));
    }
    if let Some(parent) = &project.part_of {
        rows.push(format!(
            "**Part of:** {}",
            link(&parent.name, &format!("{site}{}", parent.path))
        ));
    }
    if let Some(expense) = project.total_expense {
        rows.push(format!("**Total expense:** ${expense:.2}"));
    }
    if let Some(url) = &project.android_app {
        rows.push(format!("**Android app:** {}", autolink(url)));
    }
    if let Some(url) = &project.ios_app {
        rows.push(format!("**iOS app:** {}", autolink(url)));
    }
    if let Some(url) = &project.other_app {
        rows.push(format!("**App:** {}", autolink(url)));
    }
    let materials = crate::rich_text::markdown(&project.materials);
    if !materials.is_empty() {
        rows.push(format!(
            "**Materials:** {}",
            materials.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
    }
    if !project.special_skills.is_empty() {
        rows.push(format!(
            "**Special skills:** {}",
            inline(&project.special_skills)
        ));
    }
    if !project.audience.is_empty() {
        rows.push(format!(
            "**Ideal age group:** {}",
            finder("audience", &project.audience)
        ));
    }
    if let Some(setting) = project.setting {
        rows.push(format!("**Spend the time:** {setting}"));
    }
    if !project.frequency.is_empty() {
        rows.push(format!(
            "**Ideal frequency:** {}",
            inline(&project.frequency)
        ));
    }
    if let Some(time) = project.average_time {
        rows.push(format!("**Average time:** {}", inline(time)));
    }
    if !project.activities.is_empty() {
        rows.push(format!(
            "**Type of activity:** {}",
            finder("activity", &project.activities)
        ));
    }
    if !project.topics.is_empty() {
        rows.push(format!("**Topics:** {}", finder("topic", &project.topics)));
    }
    if let Some(url) = &project.training_materials {
        rows.push(format!("**Training materials:** {}", autolink(url)));
    }
    if let Some(url) = &project.classroom_materials {
        rows.push(format!("**Classroom materials:** {}", autolink(url)));
    }
    if !project.references.is_empty() {
        let references: Vec<String> = project
            .references
            .iter()
            .map(|reference| match &reference.url {
                Some(url) => link(&reference.label, url),
                None => inline(&reference.label),
            })
            .collect();
        rows.push(format!(
            "**Media mentions & publications:** {}",
            references.join("; ")
        ));
    }
    if !project.tags.is_empty() {
        rows.push(format!("**Tags:** {}", inline(&project.tags.join(", "))));
    }
    if let Some(url) = &project.url {
        rows.push(format!("**Website:** {}", link(&project.name, url)));
    }
    if let Some(updated) = project.updated {
        rows.push(format!("**Last updated:** {}", iso_date(updated)));
    }
    if let Some(provider) = &project.provided_by {
        rows.push(format!(
            "**Provided to SciStarter by:** {}",
            inline(provider)
        ));
    }
    rows
}

/// The day `at` falls on, in UTC, as `YYYY-MM-DD`, as the page says when it
/// last changed.
pub fn iso_date(at: Timestamp) -> String {
    at.strftime("%Y-%m-%d").to_string()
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

    fn review() -> ReviewForDisplay {
        ReviewForDisplay {
            user_id: ulid::Ulid::nil().to_string(),
            user_handle: "stargazer".into(),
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
- **Off-site Project:** This project takes place outside of SciStarter. You'll have to tell us if you've joined the project in your dashboard (after clicking the visit link below) or below.
- **SciStarter Affiliate:** Your participation in this project will be recorded and credited in your SciStarter dashboard!
- **Visit:** [https://www.zooniverse.org/projects/inspector](<https://www.zooniverse.org/projects/inspector>)

## Description

Telescope images often contain false features.

## How to get started

Artifact InSPECtor is hosted on Zooniverse. Connect once to credit contributions to this project on your SciStarter Dashboard.

1. [Log in or sign up on SciStarter](<{site}/login?next=%2Fprojects%2Fartifact-inspector>)
2. [Log in or sign up on Zooniverse](<https://www.zooniverse.org/>)
3. Enter your Zooniverse username on this project's page

{hint}

Only classifications made after connecting can be credited.

## More about the project

- **How-to video:** [How to do Artifact InSPECtor](<https://example.org/video>)
- **Materials:** An internet-connected computer, tablet, or smartphone
- **Ideal age group:** [Adults](<{site}/finder?audience=Adults>)
- **Average time:** Fifteen minutes
- **Topics:** [Physics](<{site}/finder?topic=Physics>), [Astronomy & Space](<{site}/finder?topic=Astronomy%20%26%20Space>)
- **Tags:** nasa, universe
- **Website:** [Artifact InSPECtor](<https://www.zooniverse.org/projects/inspector>)
- **Last updated:** 2026-09-30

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
    fn a_project_that_has_ended_says_so() {
        let mut project = inspector();
        project.end = Some(at("2026-11-01T00:00:00Z"));

        let markdown = page(&project, &[], at("2026-11-25T12:00:00Z"));

        check!(markdown.contains("\n**This project has ended**\n"));
    }
}
