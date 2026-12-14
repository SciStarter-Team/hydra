//! The design guide, as an editor's assistant reads it.
//!
//! The guide people read is the set of pages under `/-static/design/`. An
//! assistant is given the same pages, as Markdown: the topics are the guides
//! the hub (`design/index.html`) lists, and each "Build it" panel, which a
//! browser fills from the samples beside it, is replaced by the HTML of
//! those samples, which is what an assistant writing a page needs. Ahead of
//! them comes what holds for editors' pages alone, written out from the
//! rules the pages are checked by, so that what the assistant is told and
//! what is enforced cannot differ.

use std::fmt::Write as _;

use anyhow::{Error, anyhow};
use strum::IntoEnumIterator;

use super::{
    condition,
    edit::MAX_HTML_BYTES,
    markup::{HTML_ELEMENTS, SVG_ELEMENTS, WIDGET_ELEMENT},
    metadata::PageType,
};

/// One of the guide's topics: a page of the design guide.
#[derive(Debug, Clone, PartialEq)]
pub struct Topic {
    /// What it is asked for by: its page's name, without `.html`.
    pub name: String,
    pub title: String,
    /// What it covers, as the hub says.
    pub summary: String,
}

/// A page of the design guide, as this frontend serves it.
fn design_page(file: &str) -> Result<String, Error> {
    let file = crate::Static::get(&format!("design/{file}"))
        .ok_or_else(|| anyhow!("the design guide has no page {file}"))?;
    Ok(String::from_utf8_lossy(&file.data).into_owned())
}

/// The topics: the guides the hub lists, each with what it covers.
pub fn topics() -> Result<Vec<Topic>, Error> {
    Ok(topics_in(&design_page("index.html")?))
}

fn topics_in(hub: &str) -> Vec<Topic> {
    let hub = scraper::Html::parse_document(hub);
    let list = scraper::Selector::parse("ul.bullets").expect("a valid selector");
    let item = scraper::Selector::parse("li").expect("a valid selector");

    let Some(guides) = hub.select(&list).next() else {
        return Vec::new();
    };

    guides
        .select(&item)
        .filter_map(|item| {
            let link = item
                .children()
                .filter_map(scraper::ElementRef::wrap)
                .find(|child| child.value().name() == "a")?;
            let name = link
                .value()
                .attr("href")?
                .strip_suffix(".html")?
                .to_string();
            let title = words(link.text());
            // The item's own text, without the topics listed within it.
            let own: String = item
                .children()
                .filter(|child| {
                    scraper::ElementRef::wrap(*child)
                        .is_none_or(|element| element.value().name() != "ul")
                })
                .map(|child| match scraper::ElementRef::wrap(child) {
                    Some(element) => element.text().collect::<String>(),
                    None => child
                        .value()
                        .as_text()
                        .map(|text| text.to_string())
                        .unwrap_or_default(),
                })
                .collect();
            let summary = words([own.as_str()])
                .strip_prefix(&title)
                .unwrap_or_default()
                .trim_start_matches([':', ' '])
                .to_string();
            Some(Topic {
                name,
                title,
                summary,
            })
        })
        .collect()
}

fn words<'a>(text: impl IntoIterator<Item = &'a str>) -> String {
    text.into_iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The guide's opening: what holds for editors' pages, and the topics.
pub fn overview() -> Result<String, Error> {
    let mut guide = String::new();

    writeln!(guide, "# Writing SciStarter pages")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "A page is HTML for the body of a page on scistarter.org: the site puts its own \
         header, navigation and footer around it, and its head (title, description, \
         preview picture, structured data) is made from the page's details. Write only the \
         page's own content, and follow the design guide below. Where the guide says how to \
         build something in WordPress, in HTML or in CSS, follow the HTML."
    )?;
    writeln!(guide)?;

    writeln!(guide, "## Styling")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Style with classes only: the site's own (`btn btn-primary`, `ss-container`, and the \
         others the guide shows) and Tailwind's utilities (`grid md:grid-cols-3 gap-4`, \
         `text-primary`, `p-6`), which are built for each page when it is saved, using the \
         site's theme. Colors, sizes and spacing come from the theme: write `text-primary`, \
         never `text-[#04A0C3]`; arbitrary values in square brackets are refused unless the \
         site itself already uses them. The style attribute and `<style>` are refused. A \
         class neither the site nor Tailwind defines does nothing, and saving says so."
    )?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Write for phones first: the base classes are the phone's, and `sm:`, `md:` and `lg:` \
         add to them as the screen widens. Make every button and link a visitor taps at \
         least 44 pixels high (`min-h-[44px]` is one the site uses)."
    )?;
    writeln!(guide)?;

    writeln!(guide, "## What a page may hold")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "These elements: {}. For icons, SVG with {}.",
        list(
            HTML_ELEMENTS
                .iter()
                .filter(|element| **element != WIDGET_ELEMENT)
        ),
        list(SVG_ELEMENTS.iter())
    )?;
    writeln!(guide)?;
    writeln!(
        guide,
        "No scripts or event handlers, no forms, and no frames but YouTube videos (paste \
         YouTube's embed code; the site shows a preview until the visitor plays it). An \
         interactive part, such as a list drawn from the site's data, is a widget. Links go \
         to web addresses, to pages of the site (`/finder`), to email addresses (`mailto:`) \
         or to phone numbers (`tel:`). A page holds at most {} KB of HTML.",
        MAX_HTML_BYTES / 1024
    )?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Pictures come from the editors' image library (list_images): the editor uploads \
         them there, and each has an address and a description to use as its alt text. Give \
         every picture alt text, or `alt=\"\"` if it is only decoration."
    )?;
    writeln!(guide)?;

    writeln!(guide, "## Widgets")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "A widget is a part of the page drawn from the site's data each time it is shown. \
         Place one as `<{WIDGET_ELEMENT} name=\"NAME\" PARAMETER=\"VALUE\"></{WIDGET_ELEMENT}>`; \
         list_widgets says what each shows and the parameters it takes."
    )?;
    writeln!(guide)?;

    writeln!(guide, "## Parts for some visitors only")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "A class on an element shows it only to some visitors: `when-signed-in`, \
         `when-signed-out`, `when-badge-NAME` (visitors holding that badge) and \
         `unless-badge-NAME` (visitors who don't, including those not signed in). The badges' \
         names are {}. Everyone is sent the whole page, so this is for fitting a page to its \
         reader, never for keeping anything from anyone. Search engines and AI tools read the \
         page as someone not signed in.",
        condition::badge_list()
    )?;
    writeln!(guide)?;

    writeln!(guide, "## A page's details")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Search engines, link previews and AI tools read these, so write them for people \
         deciding whether to visit:"
    )?;
    writeln!(guide)?;
    writeln!(
        guide,
        "- title: what the page is, in under 60 characters, without \"SciStarter\" (the site \
         adds it)."
    )?;
    writeln!(
        guide,
        "- description: one or two sentences on what the page offers, in 50 to 160 characters."
    )?;
    writeln!(
        guide,
        "- image and image_alt: the picture a shared link shows (from the image library), and \
         what it shows."
    )?;
    writeln!(guide, "- page_type, one of:")?;
    for page_type in PageType::iter() {
        writeln!(
            guide,
            "  - `{}`: {}",
            page_type.name(),
            page_type.description()
        )?;
    }
    writeln!(
        guide,
        "- author: who wrote an article. Other pages are SciStarter's own."
    )?;
    writeln!(
        guide,
        "- indexable: false keeps a page out of search engines and the site's search, for a \
         page such as a thank-you page that only makes sense reached from elsewhere."
    )?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Give the page one `<h1>`, and step its headings down one level at a time."
    )?;
    writeln!(guide)?;

    writeln!(guide, "## Drafts and publishing")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Saving a page saves a draft; visitors see only what is published. Give the editor \
         the draft's preview address after each change, and publish only when they say to. \
         Every change names the version it was made to (base_version), as get_page gives it, \
         and is refused if the page has changed since: get it again and redo the change."
    )?;
    writeln!(guide)?;

    writeln!(guide, "## The design guide")?;
    writeln!(guide)?;
    writeln!(
        guide,
        "Read a topic with read_design_guide, giving its name; a link in one topic to \
         another page of the guide (/-static/design/NAME.html) is the topic NAME. Start \
         with design-guide. Values the guide gives as names are the theme's: a color \
         `primary-action` is `text-primary-action`, `bg-primary-action` or \
         `border-primary-action`, a size `text-base` is that class, and spacing `4` is \
         `p-4`, `m-4` or `gap-4`."
    )?;
    writeln!(guide)?;
    for topic in topics()? {
        writeln!(
            guide,
            "- `{}`: {}. {}",
            topic.name, topic.title, topic.summary
        )?;
    }

    Ok(guide)
}

/// The topic `name`, as Markdown.
pub fn topic(name: &str) -> Result<String, Error> {
    let known = topics()?;
    if !known.iter().any(|topic| topic.name == name) {
        return Err(anyhow!(
            "The design guide has no topic {name}. Its topics are: {}.",
            known
                .iter()
                .map(|topic| topic.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }

    let mut text = as_markdown(&design_page(&format!("{name}.html"))?)?;
    if !text.starts_with("# ") {
        let title = known
            .iter()
            .find(|topic| topic.name == name)
            .map(|topic| topic.title.as_str())
            .unwrap_or(name);
        text = format!("# {title}\n\n{text}");
    }
    if name == "icons" {
        text.push_str(&icons()?);
    }
    Ok(text)
}

/// Every icon the site draws, as the icon guide's page shows them, for
/// pasting into a page.
fn icons() -> Result<String, Error> {
    let drawn = crate::design::icons_drawn();
    let mut text = String::new();

    writeln!(text)?;
    writeln!(text)?;
    writeln!(text, "## The icons")?;
    writeln!(text)?;
    writeln!(
        text,
        "Each as the site draws it. Paste it beside the words it goes with, and size it with \
         classes (`w-5 h-5`)."
    )?;
    for (heading, icons) in [
        ("Line icons", &drawn.line),
        ("Social networks", &drawn.social),
    ] {
        writeln!(text)?;
        writeln!(text, "### {heading}")?;
        for icon in icons {
            writeln!(text)?;
            writeln!(text, "`{}`:", icon.name)?;
            writeln!(text)?;
            writeln!(text, "```html")?;
            writeln!(text, "{}", icon.svg.trim())?;
            writeln!(text, "```")?;
        }
    }

    Ok(text)
}

/// A page of the design guide as Markdown, its "Build it" panels replaced
/// by the HTML of their samples, and each value its browser measures given
/// as the token or class it comes from ([`placeholder`]).
fn as_markdown(page: &str) -> Result<String, Error> {
    let samples = samples(page);
    let classes = classes_by_id(page);
    let guide = format!("https://{}/-static/design/", env!("DOMAIN"));

    let body = lol_html::rewrite_str(
        page,
        lol_html::RewriteStrSettings::new()
            .append_element_content_handler(lol_html::element!("*", |element| {
                if let Some(value) = placeholder(element, &classes) {
                    element.set_inner_content(&value, lol_html::html_content::ContentType::Html);
                }
                Ok(())
            }))
            .append_element_content_handler(lol_html::element!("a[href]", |element| {
                // Another page of the guide, which is a topic too.
                let href = element.get_attribute("href").unwrap_or_default();
                let page = href.split('#').next().unwrap_or_default();
                if page.ends_with(".html") && !page.contains('/') {
                    element.set_attribute("href", &format!("{guide}{href}"))?;
                }
                Ok(())
            }))
            .append_element_content_handler(lol_html::element!(
                "head, script, style, nav.dg-toc, .dg-hover-row, [aria-hidden=true]",
                |element| {
                    element.remove();
                    Ok(())
                }
            ))
            .append_element_content_handler(lol_html::element!(".dg-build", |element| {
                let wanted = element.get_attribute("data-html").as_deref() != Some("none");
                let shown: Vec<&str> = element
                    .get_attribute("data-sample")
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|id| samples.iter().find(|(sample, _)| sample == id))
                    .map(|(_, html)| html.as_str())
                    .collect();
                let code = if wanted && !shown.is_empty() {
                    format!(
                        "<p>The HTML:</p><pre><code class=\"language-html\">{}</code></pre>",
                        crate::component::html_escape(&shown.join("\n"))
                    )
                } else {
                    String::new()
                };
                element.replace(&code, lol_html::html_content::ContentType::Html);
                Ok(())
            })),
    )?;

    Ok(htmd::HtmlToMarkdown::builder()
        .skip_tags(vec!["svg"])
        .build()
        .convert(&body)?
        .trim()
        .to_string())
}

/// What a placeholder the guide's scripts fill in a browser stands for, as
/// HTML, in
/// the terms an author of HTML uses: a color as its theme name (`text-NAME`,
/// `bg-NAME`), a size as its class, a spacing step as its step, and a
/// measured value as the property of the classes it is measured on.
fn placeholder(
    element: &lol_html::html_content::Element,
    classes: &std::collections::HashMap<String, String>,
) -> Option<String> {
    let attribute = |name: &str| element.get_attribute(name);

    if let Some(color) = attribute("data-hex")
        .or_else(|| attribute("data-color-name"))
        .or_else(|| attribute("data-wp-pick"))
    {
        return Some(code(&color));
    }
    if let Some(variable) = attribute("data-hex-var") {
        return Some(code(variable.trim_start_matches("--color-")));
    }
    if let Some(size) = attribute("data-var-px") {
        return Some(code(size.trim_start_matches("--")));
    }
    if let Some(step) = attribute("data-space") {
        return Some(format!("spacing {}", code(&step)));
    }
    if let Some(block) = attribute("data-wp-block") {
        return Some(crate::component::html_escape(&block));
    }

    let property = attribute("data-prop").map(|property| {
        // fontFamily -> font-family
        property
            .chars()
            .flat_map(|c| {
                if c.is_ascii_uppercase() {
                    vec!['-', c.to_ascii_lowercase()]
                } else {
                    vec![c]
                }
            })
            .collect::<String>()
    })?;
    let on = match (attribute("data-measure"), attribute("data-measure-like")) {
        (Some(id), _) => classes
            .get(&id)
            .filter(|class| !class.is_empty())
            .map(|class| {
                format!(
                    ".{}",
                    class.split_whitespace().collect::<Vec<_>>().join(".")
                )
            }),
        (None, Some(selector)) => Some(selector),
        (None, None) => None,
    }?;
    Some(format!("the {property} of {}", code(&on)))
}

/// `text` as code, in HTML.
fn code(text: &str) -> String {
    format!("<code>{}</code>", crate::component::html_escape(text))
}

/// The classes of each element with an id, without the guide's own.
fn classes_by_id(page: &str) -> std::collections::HashMap<String, String> {
    let document = scraper::Html::parse_document(page);
    let with_id = scraper::Selector::parse("[id]").expect("a valid selector");

    document
        .select(&with_id)
        .filter_map(|element| {
            let id = element.value().attr("id")?.to_string();
            let class = element
                .value()
                .attr("class")
                .unwrap_or_default()
                .split_whitespace()
                .filter(|class| !class.starts_with("dg-"))
                .collect::<Vec<_>>()
                .join(" ");
            Some((id, class))
        })
        .collect()
}

/// Every sample a "Build it" panel names, by id, with the HTML a page would
/// use: without its id and the guide's own `dg-` classes.
fn samples(page: &str) -> Vec<(String, String)> {
    let document = scraper::Html::parse_document(page);
    let panels = scraper::Selector::parse(".dg-build[data-sample]").expect("a valid selector");

    let ids: Vec<String> = document
        .select(&panels)
        .filter_map(|panel| panel.value().attr("data-sample"))
        .flat_map(str::split_whitespace)
        .map(str::to_string)
        .collect();

    ids.into_iter()
        .filter_map(|id| {
            let selector = scraper::Selector::parse(&format!("[id=\"{id}\"]")).ok()?;
            let sample = document.select(&selector).next()?;
            let html = lol_html::rewrite_str(
                &sample.html(),
                lol_html::RewriteStrSettings::new().append_element_content_handler(
                    lol_html::element!("*", |element| {
                        if element
                            .get_attribute("id")
                            .is_some_and(|id| id.starts_with("spec-"))
                        {
                            element.remove_attribute("id");
                        }
                        if let Some(class) = element.get_attribute("class") {
                            let kept: Vec<&str> = class
                                .split_whitespace()
                                .filter(|class| !class.starts_with("dg-"))
                                .collect();
                            if kept.is_empty() {
                                element.remove_attribute("class");
                            } else {
                                element.set_attribute("class", &kept.join(" "))?;
                            }
                        }
                        for attribute in ["data-hex", "data-of"] {
                            element.remove_attribute(attribute);
                        }
                        Ok(())
                    }),
                ),
            )
            .ok()?;
            Some((id, html))
        })
        .collect()
}

/// Names in backquotes, as a sentence lists them.
fn list<'a>(names: impl Iterator<Item = &'a &'a str>) -> String {
    names
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_topics_are_the_guides_the_hub_lists() {
        let topics = topics().unwrap();
        let names: Vec<&str> = topics.iter().map(|topic| topic.name.as_str()).collect();

        check!(names.contains(&"design-guide"));
        check!(names.contains(&"buttons"));
        check!(names.contains(&"icons"));
        // Mockups are not guides.
        check!(!names.contains(&"finder"));

        let buttons = topics.iter().find(|topic| topic.name == "buttons").unwrap();
        check!(buttons.title == "Links and buttons");
        check!(buttons.summary.starts_with("links, buttons"));
    }

    #[test]
    fn every_topic_reads_as_markdown() {
        for topic in topics().unwrap() {
            let text = super::topic(&topic.name).unwrap();
            check!(
                text.starts_with("# "),
                "{} begins {:?}",
                topic.name,
                &text[..40.min(text.len())]
            );
            // The guide's own scripts are gone; a script it shows other sites
            // how to use stays, in a code sample.
            check!(!text.contains("guide.js"));
        }
    }

    #[test]
    fn a_build_panel_becomes_the_html_of_its_samples() {
        let text = topic("buttons").unwrap();

        check!(text.contains("The HTML:"));
        check!(text.contains(r##"<a class="btn btn-primary" href="#buttons">Primary button</a>"##));
        check!(!text.contains("spec-btn-primary"));
        check!(!text.contains("dg-hover"));
    }

    #[test]
    fn measured_values_are_given_as_what_they_come_from() {
        let text = topic("design-guide").unwrap();

        check!(!text.contains(", ,"));
        check!(text.contains("`primary-action`"));
        check!(text.contains("spacing `8`"));
        check!(text.contains(&format!(
            "(https://{}/-static/design/icons.html)",
            env!("DOMAIN")
        )));
    }

    #[test]
    fn the_icons_are_given_out() {
        let text = topic("icons").unwrap();

        check!(text.contains("## The icons"));
        check!(text.matches("```html").count() > 10);
    }

    #[test]
    fn an_unknown_topic_names_the_known_ones() {
        let refused = topic("finder").unwrap_err().to_string();

        check!(refused.contains("design-guide"));
    }

    #[test]
    fn the_overview_states_the_rules_pages_are_checked_by() {
        let overview = overview().unwrap();

        check!(overview.contains("`blockquote`"));
        check!(!overview.contains("`ss-widget`, "));
        check!(overview.contains("`faq_page`"));
        check!(overview.contains("ambassador"));
        check!(overview.contains("- `buttons`: Links and buttons."));
    }
}
