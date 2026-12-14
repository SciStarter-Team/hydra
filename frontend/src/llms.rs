//! `/llms.txt` (<https://llmstxt.org>): the site as an AI tool is best
//! shown it. A short account of SciStarter, its main places, and every page
//! its editors have published for search, each linked to as Markdown.

use std::fmt::Write as _;

use anyhow::Error;
use poem::{Response, handler};

use crate::{
    component::detail_page::markdown::{SUFFIX, inline, site},
    editor::page::EditorPage,
};

/// The places on the site an AI tool is told of, with what each offers.
const PLACES: &[(&str, &str, &str)] = &[
    (
        "Project finder",
        "/finder",
        "every citizen science project and event SciStarter lists, searchable by topic, \
         place, age and activity",
    ),
    (
        "Communities",
        "/communities",
        "groups of people doing citizen science together",
    ),
    (
        "SciStarter by the numbers",
        "/data",
        "how many people take part, and in what",
    ),
    (
        "API",
        "/api",
        "how to read and add projects and events in SciStarter by program",
    ),
];

#[handler]
pub async fn llms_txt() -> Result<Response, Error> {
    Ok(Response::builder()
        .content_type("text/markdown; charset=utf-8")
        .body(llms(&EditorPage::all().await?)?))
}

fn llms(pages: &[(crate::entity::Entity, EditorPage)]) -> Result<String, Error> {
    let site = site();
    let mut text = String::new();

    writeln!(text, "# SciStarter")?;
    writeln!(text)?;
    writeln!(
        text,
        "> SciStarter connects people with citizen science: research projects and events \
         anyone can take part in, from wherever they are."
    )?;
    writeln!(text)?;
    writeln!(
        text,
        "Every project, event and page described here can be read as Markdown: add `{SUFFIX}` \
         to its address, or ask for `text/markdown`."
    )?;
    writeln!(text)?;
    writeln!(text, "## Places")?;
    writeln!(text)?;
    for (name, path, offers) in PLACES {
        writeln!(text, "- [{name}]({site}{path}): {offers}")?;
    }

    let listed: Vec<String> = pages
        .iter()
        .filter(|(entity, _)| entity.publish())
        .filter_map(|(entity, page)| {
            let live = page.live.as_ref().filter(|live| live.indexable)?;
            let mut line = format!(
                "- [{}]({site}{}{SUFFIX})",
                inline(&live.title),
                entity.canonical_path()
            );
            if !live.description.is_empty() {
                line.push_str(&format!(": {}", inline(&live.description)));
            }
            Some(line)
        })
        .collect();

    if !listed.is_empty() {
        writeln!(text)?;
        writeln!(text, "## Pages")?;
        writeln!(text)?;
        for line in listed {
            writeln!(text, "{line}")?;
        }
    }

    Ok(text)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_places_are_linked_in_full() {
        let text = llms(&[]).unwrap();

        check!(text.starts_with("# SciStarter\n\n> "));
        check!(text.contains(&format!("- [Project finder]({}/finder): ", site())));
        check!(!text.contains("## Pages"));
    }
}
