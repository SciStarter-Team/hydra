//! What an editor's page tells the machines that read it: search engines,
//! the previews other sites and apps make of a shared link, and AI tools.
//!
//! An editor's assistant gives a page its title, description, picture (with
//! its description), the kind of page it is ([`PageType`]), and whether it
//! may be listed by search engines; everything else is worked out from the
//! page and its place in the site, so that it is never out of step with
//! them:
//!
//! - Open Graph and Twitter tags, for link previews
//!   (`templates/pages/editor_page.stpl.html`);
//! - schema.org JSON-LD ([`json_ld`]): the page as its kind, within the
//!   site, published by SciStarter ([`crate::organization`]), with its trail
//!   of parent pages ([`breadcrumbs`]), the questions an FAQ page answers
//!   ([`questions`]), and an article's author and dates;
//! - the page as Markdown ([`markdown`]), at its address with `.md` on the
//!   end, as project and event pages are, for AI tools that read text;
//! - its entries in the sitemap and in `/llms.txt`.

use std::fmt::Write as _;

use anyhow::Error;
use common::timestring::TimeString;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::page::{EditorPage, Revision};
use crate::component::detail_page::markdown::{inline, site};

/// The kind of page an editor's page is, to search engines.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    Serialize,
    Deserialize,
    strum::EnumString,
    strum::AsRefStr,
    strum::EnumIter,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum PageType {
    #[default]
    WebPage,
    AboutPage,
    ContactPage,
    FaqPage,
    CollectionPage,
    Article,
}

impl PageType {
    /// Its name as written in a page's details.
    pub fn name(self) -> &'static str {
        match self {
            PageType::WebPage => "web_page",
            PageType::AboutPage => "about_page",
            PageType::ContactPage => "contact_page",
            PageType::FaqPage => "faq_page",
            PageType::CollectionPage => "collection_page",
            PageType::Article => "article",
        }
    }

    /// The schema.org type of the page.
    pub fn schema_type(self) -> &'static str {
        match self {
            PageType::WebPage | PageType::Article => "WebPage",
            PageType::AboutPage => "AboutPage",
            PageType::ContactPage => "ContactPage",
            PageType::FaqPage => "FAQPage",
            PageType::CollectionPage => "CollectionPage",
        }
    }

    /// Its Open Graph type.
    pub fn og_type(self) -> &'static str {
        match self {
            PageType::Article => "article",
            _ => "website",
        }
    }

    /// When to choose it, for an assistant.
    pub fn description(self) -> &'static str {
        match self {
            PageType::WebPage => "any page that is none of the others",
            PageType::AboutPage => "a page about SciStarter, a program, or a team",
            PageType::ContactPage => "a page telling people how to reach someone",
            PageType::FaqPage => {
                "questions and their answers, each question a <details> element whose \
                 <summary> is the question; search engines are told of every one"
            }
            PageType::CollectionPage => {
                "a page that is mostly a list of other things: resources, projects, kits"
            }
            PageType::Article => {
                "a dated piece of writing, such as news or a story, with an author"
            }
        }
    }
}

/// One step of the trail from the home page to a page.
#[derive(Debug, Clone, PartialEq)]
pub struct Crumb {
    pub name: String,
    pub url: String,
}

/// The trail from the home page to the page at `slug`, called `title`:
/// through each page above it (`training` above `training/faq`) that is a
/// published editors' page, since a step needs a name.
pub async fn breadcrumbs(slug: &str, title: &str) -> Result<Vec<Crumb>, Error> {
    let mut crumbs = vec![Crumb {
        name: "Home".to_string(),
        url: format!("{}/", site()),
    }];

    let segments: Vec<&str> = slug.split('/').collect();
    for depth in 1..segments.len() {
        let above = segments[..depth].join("/");
        if let Some((entity, page)) = EditorPage::at(&above).await?
            && entity.publish()
            && let Some(live) = &page.live
        {
            crumbs.push(Crumb {
                name: live.title.clone(),
                url: format!("{}/{above}", site()),
            });
        }
    }

    crumbs.push(Crumb {
        name: title.to_string(),
        url: format!("{}/{slug}", site()),
    });

    Ok(crumbs)
}

/// A question an FAQ page answers.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub question: String,
    pub answer: String,
}

/// The questions `html` answers: each `<details>`, its `<summary>` the
/// question and the rest of it the answer.
pub fn questions(html: &str) -> Vec<Question> {
    let fragment = scraper::Html::parse_fragment(html);
    let details = scraper::Selector::parse("details").expect("a valid selector");

    fragment
        .select(&details)
        .filter_map(|details| {
            let mut question = None;
            let mut answer = Vec::new();
            for child in details.children() {
                match scraper::ElementRef::wrap(child) {
                    Some(element) if element.value().name() == "summary" && question.is_none() => {
                        question = Some(words(element.text()));
                    }
                    Some(element) => answer.push(words(element.text())),
                    None => {
                        if let Some(text) = child.value().as_text() {
                            answer.push(words([&**text]));
                        }
                    }
                }
            }
            let question = question.filter(|question| !question.is_empty())?;
            let answer = words(answer.iter().flat_map(|piece| [piece.as_str(), " "]));
            (!answer.is_empty()).then_some(Question { question, answer })
        })
        .collect()
}

/// The words of `text`, pieces of one text that may break mid-word, with
/// one space between each.
fn words<'a>(text: impl IntoIterator<Item = &'a str>) -> String {
    text.into_iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a page's schema.org description is made from.
pub struct Described<'a> {
    pub revision: &'a Revision,
    /// Its canonical address.
    pub url: &'a str,
    pub language: &'a str,
    /// Its picture's absolute address.
    pub image: Option<&'a str>,
    /// When it was first published.
    pub published: Option<&'a TimeString>,
    pub crumbs: &'a [Crumb],
    pub questions: &'a [Question],
}

/// The page as schema.org JSON-LD: the page, the site it is part of,
/// SciStarter, the trail to it, and for an article the article.
pub fn json_ld(described: &Described) -> Value {
    let revision = described.revision;
    let page_id = format!("{}#page", described.url);
    let website_id = format!("{}/#website", site());
    let modified = revision.saved().to_string();

    let mut page = Map::new();
    page.insert("@type".into(), json!(revision.page_type.schema_type()));
    page.insert("@id".into(), json!(page_id));
    page.insert("url".into(), json!(described.url));
    page.insert("name".into(), json!(revision.title));
    if !revision.description.is_empty() {
        page.insert("description".into(), json!(revision.description));
    }
    page.insert("inLanguage".into(), json!(described.language));
    page.insert("isPartOf".into(), json!({"@id": website_id}));
    page.insert("publisher".into(), json!({"@id": crate::organization::ID}));
    page.insert(
        "breadcrumb".into(),
        json!({"@id": format!("{}#breadcrumb", described.url)}),
    );
    if let Some(image) = described.image {
        page.insert("primaryImageOfPage".into(), image_object(image, revision));
    }
    if let Some(published) = described.published {
        page.insert("datePublished".into(), json!(published.to_string()));
    }
    page.insert("dateModified".into(), json!(modified));
    if revision.page_type == PageType::FaqPage && !described.questions.is_empty() {
        let questions: Vec<Value> = described
            .questions
            .iter()
            .map(|question| {
                json!({
                    "@type": "Question",
                    "name": question.question,
                    "acceptedAnswer": {"@type": "Answer", "text": question.answer},
                })
            })
            .collect();
        page.insert("mainEntity".into(), Value::Array(questions));
    }

    let mut organization = crate::organization::organization();
    if let Some(organization) = organization.as_object_mut() {
        organization.remove("@context");
    }

    let mut graph = vec![
        Value::Object(page),
        json!({
            "@type": "WebSite",
            "@id": website_id,
            "url": format!("{}/", site()),
            "name": "SciStarter",
            "publisher": {"@id": crate::organization::ID},
        }),
        organization,
        json!({
            "@type": "BreadcrumbList",
            "@id": format!("{}#breadcrumb", described.url),
            "itemListElement": described
                .crumbs
                .iter()
                .enumerate()
                .map(|(position, crumb)| json!({
                    "@type": "ListItem",
                    "position": position + 1,
                    "name": crumb.name,
                    "item": crumb.url,
                }))
                .collect::<Vec<_>>(),
        }),
    ];

    if revision.page_type == PageType::Article {
        let mut article = Map::new();
        article.insert("@type".into(), json!("Article"));
        article.insert("@id".into(), json!(format!("{}#article", described.url)));
        article.insert("headline".into(), json!(revision.title));
        if !revision.description.is_empty() {
            article.insert("description".into(), json!(revision.description));
        }
        article.insert("mainEntityOfPage".into(), json!({"@id": page_id}));
        article.insert(
            "author".into(),
            match &revision.author {
                Some(author) => json!({"@type": "Person", "name": author}),
                None => json!({"@id": crate::organization::ID}),
            },
        );
        article.insert("publisher".into(), json!({"@id": crate::organization::ID}));
        if let Some(image) = described.image {
            article.insert("image".into(), image_object(image, revision));
        }
        if let Some(published) = described.published {
            article.insert("datePublished".into(), json!(published.to_string()));
        }
        article.insert("dateModified".into(), json!(modified));
        article.insert("inLanguage".into(), json!(described.language));
        graph.push(Value::Object(article));
    }

    json!({"@context": "https://schema.org", "@graph": graph})
}

fn image_object(image: &str, revision: &Revision) -> Value {
    let mut object = Map::new();
    object.insert("@type".into(), json!("ImageObject"));
    object.insert("url".into(), json!(image));
    if let Some(alt) = &revision.image_alt {
        object.insert("caption".into(), json!(alt));
    }
    Value::Object(object)
}

/// The page as Markdown, from `html`, its body as an anonymous visitor sees
/// it with its widgets drawn: under its title, unless its body begins with
/// a heading of its own, with every address on the site made absolute, so
/// that the text means the same wherever it is read.
pub fn markdown(revision: &Revision, html: &str, url: &str) -> Result<String, Error> {
    let html = absolute_addresses(html)?;
    let body = htmd::HtmlToMarkdown::builder()
        .skip_tags(vec!["svg", "iframe"])
        .build()
        .convert(&html)?;
    let body = body.trim();

    let mut page = String::new();
    if !body.starts_with("# ") {
        writeln!(page, "# {}", inline(&revision.title))?;
        writeln!(page)?;
    }
    if !body.is_empty() {
        writeln!(page, "{body}")?;
        writeln!(page)?;
    }
    writeln!(page, "---")?;
    writeln!(page)?;
    writeln!(
        page,
        "From SciStarter, at <{url}>; last changed {}.",
        revision.saved().to_string().get(..10).unwrap_or_default()
    )?;

    Ok(page)
}

/// `html` with each link and picture on the site given its full address.
fn absolute_addresses(html: &str) -> Result<String, Error> {
    let site = site();
    let absolute = |value: String| {
        if value.starts_with('/') && !value.starts_with("//") {
            format!("{site}{value}")
        } else {
            value
        }
    };

    Ok(lol_html::rewrite_str(
        html,
        lol_html::RewriteStrSettings::new()
            .append_element_content_handler(lol_html::element!("a[href]", |element| {
                let href = absolute(element.get_attribute("href").unwrap_or_default());
                element.set_attribute("href", &href)?;
                Ok(())
            }))
            .append_element_content_handler(lol_html::element!("img[src]", |element| {
                let src = absolute(element.get_attribute("src").unwrap_or_default());
                element.set_attribute("src", &src)?;
                Ok(())
            })),
    )?)
}

#[cfg(test)]
mod tests;
