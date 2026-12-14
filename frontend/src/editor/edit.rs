//! What can be done to an editor's page: making one, changing it, publishing
//! and unpublishing it, moving it, and going back to an earlier version.
//!
//! Every change that saves a page checks it first ([`super::markup`]), and
//! refuses it, naming everything wrong, rather than save part of it. A change
//! names the revision it was made to (`base`), and is refused if the page
//! has been saved since, so that an assistant never overwrites a change it
//! has not seen: two editors, or one editor's two assistants, may be at work
//! on the same page.

use std::{collections::BTreeSet, fmt};

use anyhow::Error;
use common::{
    message::log::{Housekeeping, PageChange},
    service::log_activity,
};
use ulid::Ulid;

use super::{
    condition::{self, Viewer},
    markup,
    metadata::{self, PageType},
    page::{EditorPage, Revision},
    style,
};
use crate::{
    entity::{Entity, EntityKind, EntityTarget},
    loopback,
    peering::LoadStorePeered,
};

/// The most a page's body may hold. The largest hand-written page on the
/// site is under a quarter of this; a page and two of its revisions must fit
/// in one message to the other frontends.
pub const MAX_HTML_BYTES: usize = 256 * 1024;

const MAX_TITLE_CHARS: usize = 120;
const MAX_DESCRIPTION_CHARS: usize = 300;
const MAX_NOTE_CHARS: usize = 500;
const MAX_SLUG_CHARS: usize = 100;

/// How many of a page's links to the site are followed to see where they
/// lead.
const MAX_LINKS_CHECKED: usize = 40;

/// Who makes a change, and through which assistant.
#[derive(Debug, Clone)]
pub struct Author {
    /// The person, if one person made the change.
    pub user_id: Option<Ulid>,
    pub via: String,
}

/// What a page shows, and what it says of itself
/// ([`super::metadata`]).
#[derive(Debug, Clone)]
pub struct Content {
    pub title: String,
    pub description: String,
    pub image: Option<String>,
    pub image_alt: Option<String>,
    pub page_type: PageType,
    pub indexable: bool,
    pub author: Option<String>,
    pub html: String,
}

impl Content {
    /// A new page's content: `html` and nothing else, so a page searches
    /// and search engines may find it until told otherwise.
    pub fn new(html: String) -> Content {
        Content {
            title: String::new(),
            description: String::new(),
            image: None,
            image_alt: None,
            page_type: PageType::default(),
            indexable: true,
            author: None,
            html,
        }
    }
}

impl From<&Revision> for Content {
    fn from(revision: &Revision) -> Self {
        Content {
            title: revision.title.clone(),
            description: revision.description.clone(),
            image: revision.image.clone(),
            image_alt: revision.image_alt.clone(),
            page_type: revision.page_type,
            indexable: revision.indexable,
            author: revision.author.clone(),
            html: revision.html.clone(),
        }
    }
}

/// A page as a change left it.
#[derive(Debug)]
pub struct Done {
    pub slug: String,
    pub page: EditorPage,
    pub published: bool,
    /// Whether the change saved a new revision.
    pub saved: bool,
    /// What is worth improving about the page.
    pub advice: Vec<String>,
}

/// Why a change was not made.
#[derive(Debug)]
pub enum Refusal {
    /// The page would break the rules.
    Problems {
        problems: Vec<String>,
        advice: Vec<String>,
    },
    /// The page has been saved since the revision the change was made to.
    Stale {
        head: Ulid,
    },
    /// There is no editor's page at the address.
    NoPage(String),
    /// The change can't be made, for the reason given.
    Cannot(String),
    Failed(Error),
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Self {
        Refusal::Failed(error)
    }
}

impl From<sqlx::Error> for Refusal {
    fn from(error: sqlx::Error) -> Self {
        Refusal::Failed(error.into())
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Problems { problems, advice } => {
                writeln!(f, "Nothing was saved. Put these right, then try again:")?;
                for problem in problems {
                    writeln!(f, "- {problem}")?;
                }
                if !advice.is_empty() {
                    writeln!(f, "\nAlso worth improving:")?;
                    for advice in advice {
                        writeln!(f, "- {advice}")?;
                    }
                }
                Ok(())
            }
            Refusal::Stale { head } => write!(
                f,
                "Nothing was changed: the page has been saved since the version you were \
                 working from, and is now at version {head}. Get the page again, and make \
                 your change to what it holds now."
            ),
            Refusal::NoPage(slug) => write!(
                f,
                "There is no editors' page at /{slug}. list_pages lists the pages there are."
            ),
            Refusal::Cannot(reason) => write!(f, "{reason}"),
            Refusal::Failed(error) => write!(f, "The change failed: {error:#}"),
        }
    }
}

/// Make a page at `slug`, unpublished.
pub async fn create(
    slug: &str,
    content: Content,
    author: &Author,
    note: Option<String>,
) -> Result<Done, Refusal> {
    let slug = free_slug(slug).await?;
    let page_id = Ulid::new();
    let (revision, advice) = prepare(page_id, content, author, note).await?;
    let page = EditorPage::new(revision);

    page.store().await?;
    Entity::new_with_publish(
        &slug,
        EntityKind::EditorPage,
        EntityTarget::Ulid(page_id),
        false,
    )
    .store()
    .await?;
    log_activity(
        None,
        PageChange::EntityCreate,
        author.user_id,
        page_id,
        Some(slug.clone()),
    )
    .await?;

    Ok(Done {
        slug,
        page,
        published: false,
        saved: true,
        advice,
    })
}

/// Make the page-builder page at `slug` an editors' page holding `content`,
/// at the same address: published, if the page it replaces was. The
/// page-builder page itself is kept, though nothing leads to it any more.
pub async fn adopt(
    slug: &str,
    content: Content,
    author: &Author,
    note: Option<String>,
) -> Result<Done, Refusal> {
    let slug = slug.trim().trim_matches('/').to_string();
    let entity = Entity::load(slug.clone())
        .await
        .map_err(|_| Refusal::Cannot(format!("There is no page at /{slug}.")))?;
    if *entity.kind() != EntityKind::PageBuilder {
        return Err(Refusal::Cannot(format!(
            "/{slug} is not a page-builder page."
        )));
    }

    let page_id = Ulid::new();
    let (revision, advice) = prepare(page_id, content, author, note).await?;
    let mut page = EditorPage::new(revision);
    let published = entity.publish();
    if published {
        page.live = Some(page.head.clone());
        page.first_published = Some(entity.created().clone());
    }

    page.store().await?;
    entity
        .with_kind(EntityKind::EditorPage)
        .with_target(EntityTarget::Ulid(page_id))
        .store()
        .await?;
    log_activity(
        None,
        PageChange::EntityUpdate,
        author.user_id,
        page_id,
        Some(slug.clone()),
    )
    .await?;
    if published {
        log_activity(
            None,
            PageChange::ContentEdit,
            author.user_id,
            page_id,
            Some(page.head.revision_id.to_string()),
        )
        .await?;
    }

    Ok(Done {
        slug,
        page,
        published,
        saved: true,
        advice,
    })
}

/// Save `content` as the page's new head.
pub async fn update(
    slug: &str,
    base: Ulid,
    content: Content,
    author: &Author,
    note: Option<String>,
) -> Result<Done, Refusal> {
    let (entity, mut page) = editable(slug, base).await?;
    let (revision, advice) = prepare(page.page_id, content, author, note).await?;

    let saved = !revision.same_content(&page.head);
    if saved {
        page.head = revision;
        page.store().await?;
    }

    Ok(Done {
        slug: entity.slug().to_string(),
        published: entity.publish(),
        page,
        saved,
        advice,
    })
}

/// Save a copy of the page's revision `revision_id` as its new head.
pub async fn restore(
    slug: &str,
    base: Ulid,
    revision_id: Ulid,
    author: &Author,
    note: Option<String>,
) -> Result<Done, Refusal> {
    let (_, page) = editable(slug, base).await?;
    let revision = Revision::load(revision_id)
        .await?
        .filter(|revision| revision.page_id == page.page_id)
        .ok_or_else(|| {
            Refusal::Cannot(format!(
                "The page at /{slug} has no version {revision_id}. list_revisions lists its \
                 versions."
            ))
        })?;

    let note = note.or_else(|| Some(format!("Restored version {revision_id}")));
    update(slug, base, Content::from(&revision), author, note).await
}

/// Show the page's head to its visitors.
pub async fn publish(slug: &str, base: Ulid, author: &Author) -> Result<Done, Refusal> {
    let (entity, mut page) = editable(slug, base).await?;
    let slug = entity.slug().to_string();
    let was_published = entity.publish();

    page.live = Some(page.head.clone());
    page.first_published
        .get_or_insert_with(common::timestring::TimeString::now);
    page.store().await?;
    if !was_published {
        entity.with_publish(true).store().await?;
        log_activity(
            None,
            Housekeeping::EntityPublish,
            author.user_id,
            page.page_id,
            Some(slug.clone()),
        )
        .await?;
    }
    log_activity(
        None,
        PageChange::ContentEdit,
        author.user_id,
        page.page_id,
        Some(page.head.revision_id.to_string()),
    )
    .await?;

    Ok(Done {
        slug,
        page,
        published: true,
        saved: false,
        advice: Vec::new(),
    })
}

/// Stop showing the page to its visitors. Its address stays its own.
pub async fn unpublish(slug: &str, author: &Author) -> Result<Done, Refusal> {
    let (entity, page) = existing(slug).await?;
    let slug = entity.slug().to_string();

    if entity.publish() {
        entity.with_publish(false).store().await?;
        log_activity(
            None,
            Housekeeping::EntityUnpublish,
            author.user_id,
            page.page_id,
            Some(slug.clone()),
        )
        .await?;
    }

    Ok(Done {
        slug,
        page,
        published: false,
        saved: false,
        advice: Vec::new(),
    })
}

/// Make the page's head its live revision again, dropping the changes saved
/// since it was published.
pub async fn discard_draft(slug: &str, base: Ulid) -> Result<Done, Refusal> {
    let (entity, mut page) = editable(slug, base).await?;
    let live = page.live.clone().ok_or_else(|| {
        Refusal::Cannot(format!(
            "The page at /{slug} has never been published, so there is no published version \
             to go back to. restore_revision can bring back an earlier version."
        ))
    })?;

    let saved = live.revision_id != page.head.revision_id;
    if saved {
        page.head = live;
        page.store().await?;
    }

    Ok(Done {
        slug: entity.slug().to_string(),
        published: entity.publish(),
        page,
        saved,
        advice: Vec::new(),
    })
}

/// Move the page to `new_slug`. Its old address leads to the new one.
pub async fn rename(slug: &str, new_slug: &str, author: &Author) -> Result<Done, Refusal> {
    let (entity, page) = existing(slug).await?;
    let new_slug = free_slug(new_slug).await?;

    // Storing the page's entity under a new slug turns the old one into a
    // redirect to it (Entity::save_to_database).
    Entity::new_with_created(
        &new_slug,
        EntityKind::EditorPage,
        EntityTarget::Ulid(page.page_id),
        entity.publish(),
        entity.created().clone(),
    )
    .with_password(entity.password().map(str::to_string))
    .store()
    .await?;
    log_activity(
        None,
        PageChange::EntityUpdate,
        author.user_id,
        page.page_id,
        Some(format!("{slug} -> {new_slug}")),
    )
    .await?;

    Ok(Done {
        slug: new_slug,
        published: entity.publish(),
        page,
        saved: false,
        advice: Vec::new(),
    })
}

/// The page at `slug`.
async fn existing(slug: &str) -> Result<(Entity, EditorPage), Refusal> {
    let slug = slug.trim().trim_matches('/');
    EditorPage::at(slug)
        .await?
        .ok_or_else(|| Refusal::NoPage(slug.to_string()))
}

/// The page at `slug`, if `base` is still its head.
async fn editable(slug: &str, base: Ulid) -> Result<(Entity, EditorPage), Refusal> {
    let (entity, page) = existing(slug).await?;
    if page.head.revision_id != base {
        return Err(Refusal::Stale {
            head: page.head.revision_id,
        });
    }
    Ok((entity, page))
}

/// `slug` as a page's address, if it is one a new page may have: well
/// formed, unused, and not the address of some other part of the site.
async fn free_slug(slug: &str) -> Result<String, Refusal> {
    let slug = slug.trim().trim_matches('/').to_ascii_lowercase();
    well_formed_slug(&slug).map_err(Refusal::Cannot)?;

    if Entity::slug_exists(&slug).await? {
        return Err(Refusal::Cannot(format!(
            "/{slug} is already the address of a page. Choose another."
        )));
    }

    if !loopback::reaches_entities(&format!("/{slug}")).await? {
        return Err(Refusal::Cannot(format!(
            "/{slug} is the address of a part of the site that is not a page, so a page \
             there would never be shown. Choose another."
        )));
    }

    Ok(slug)
}

/// Refuse a slug that is not lowercase words joined by dashes, in one or
/// more segments.
fn well_formed_slug(slug: &str) -> Result<(), String> {
    let explain = || {
        format!(
            "/{slug} can't be a page's address. An address is lowercase letters, digits and \
             dashes, such as /library-kits, and may have more than one part, such as \
             /training/faq."
        )
    };

    if slug.is_empty() || slug.len() > MAX_SLUG_CHARS {
        return Err(explain());
    }

    for segment in slug.split('/') {
        let well_formed = !segment.is_empty()
            && !segment.starts_with('-')
            && !segment.ends_with('-')
            && segment
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !well_formed {
            return Err(explain());
        }
    }

    Ok(())
}

/// Check `content`, and make it a revision of the page `page_id` if it
/// passes, with advice on improving it.
async fn prepare(
    page_id: Ulid,
    content: Content,
    author: &Author,
    note: Option<String>,
) -> Result<(Revision, Vec<String>), Refusal> {
    let title = content.title.trim().to_string();
    let description = content.description.trim().to_string();
    let image = content
        .image
        .map(|image| image.trim().to_string())
        .filter(|image| !image.is_empty());
    let note = note
        .map(|note| note.trim().to_string())
        .filter(|note| !note.is_empty());
    let image_alt = content
        .image_alt
        .map(|alt| alt.trim().to_string())
        .filter(|alt| !alt.is_empty());
    let byline = content
        .author
        .map(|byline| byline.trim().to_string())
        .filter(|byline| !byline.is_empty());

    let mut problems = Vec::new();

    if title.is_empty() {
        problems.push("A page needs a title.".to_string());
    } else if title.chars().count() > MAX_TITLE_CHARS {
        problems.push(format!(
            "The title is longer than {MAX_TITLE_CHARS} characters."
        ));
    }
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        problems.push(format!(
            "The description is longer than {MAX_DESCRIPTION_CHARS} characters. Search \
             engines show about 160."
        ));
    }
    if note
        .as_ref()
        .is_some_and(|note| note.chars().count() > MAX_NOTE_CHARS)
    {
        problems.push(format!(
            "The note is longer than {MAX_NOTE_CHARS} characters."
        ));
    }
    if let Some(image) = &image
        && let Err(problem) = markup::check_picture(image)
    {
        problems.push(problem);
    }
    if image_alt
        .as_ref()
        .is_some_and(|alt| alt.chars().count() > MAX_DESCRIPTION_CHARS)
    {
        problems.push(format!(
            "The picture's description is longer than {MAX_DESCRIPTION_CHARS} characters."
        ));
    }
    if byline
        .as_ref()
        .is_some_and(|byline| byline.chars().count() > MAX_TITLE_CHARS)
    {
        problems.push(format!(
            "The author's name is longer than {MAX_TITLE_CHARS} characters."
        ));
    }
    if content.html.len() > MAX_HTML_BYTES {
        problems.push(format!(
            "The page's HTML is {} KB, more than the {} KB a page may hold. Split it into \
             more than one page.",
            content.html.len() / 1024,
            MAX_HTML_BYTES / 1024
        ));
        return Err(Refusal::Problems {
            problems,
            advice: Vec::new(),
        });
    }

    let checked = markup::check(&content.html);
    problems.extend(checked.problems);
    let mut advice = checked.advice;

    if description.is_empty() {
        advice.push(
            "The page has no description. Search engines and shared links show one: give it \
             a sentence or two saying what the page offers."
                .to_string(),
        );
    } else if description.chars().count() > 160 {
        advice.push(
            "The description is longer than the 160 characters search engines show; it will \
             be cut short."
                .to_string(),
        );
    }
    if image.is_some() && image_alt.is_none() {
        advice.push(
            "The page's picture has no description (image_alt). Link previews and screen \
             readers show one: say what the picture shows."
                .to_string(),
        );
    }
    if image.is_none() {
        advice.push(
            "The page has no picture (image). Links to it shared on social media and in \
             messages look much better with one: choose one from the image library."
                .to_string(),
        );
    }
    if byline.is_some() && content.page_type != PageType::Article {
        advice.push(
            "Only an article names its author to search engines; this page's author is kept \
             but not shown."
                .to_string(),
        );
    }
    if title.chars().count() > 60 {
        advice.push(
            "The title is longer than the 60 characters search engines show; it will be cut \
             short."
                .to_string(),
        );
    }

    let html = markup::clean(&content.html);

    // What search engines are told an FAQ page answers is what anyone can
    // read on it.
    if content.page_type == PageType::FaqPage
        && metadata::questions(
            &condition::shown_to(&html, &Viewer::default()).map_err(Error::from)?,
        )
        .is_empty()
    {
        problems.push(
            "An FAQ page needs questions that everyone can see: each a <details> element \
             whose <summary> is the question and whose rest is the answer."
                .to_string(),
        );
    }

    if !problems.is_empty() {
        return Err(Refusal::Problems { problems, advice });
    }

    let css = style::build(&checked.classes).await?;

    let unknown = style::unknown_classes(&checked.classes, &css, is_marker_class);
    if !unknown.is_empty() {
        advice.push(format!(
            "These classes do nothing, since neither the site nor Tailwind defines them: {}. \
             Check their spelling against the design guide.",
            unknown.join(", ")
        ));
    }

    advice.extend(link_advice(&html).await);

    Ok((
        Revision {
            revision_id: Ulid::new(),
            page_id,
            title,
            description,
            image,
            image_alt,
            page_type: content.page_type,
            indexable: content.indexable,
            author: byline,
            text: plain_text(&html),
            html,
            css,
            conditions: checked.conditions,
            saved_by: author.user_id,
            via: author.via.clone(),
            note,
        },
        advice,
    ))
}

/// Whether `class` is one Tailwind reads as a marker for other classes,
/// which has no rule of its own.
fn is_marker_class(class: &str) -> bool {
    let base = class.split('/').next().unwrap_or(class);
    matches!(base, "group" | "peer")
}

/// Advice on the page's links to the rest of the site that lead nowhere.
async fn link_advice(html: &str) -> Vec<String> {
    let paths = site_links(html);

    let statuses = futures::future::join_all(
        paths
            .iter()
            .map(|path| async move { (path, loopback::status(path).await) }),
    )
    .await;

    let broken: Vec<&str> = statuses
        .into_iter()
        .filter(|(_, status)| {
            status
                .as_ref()
                .is_ok_and(|status| *status == poem::http::StatusCode::NOT_FOUND)
        })
        .map(|(path, _)| path.as_str())
        .collect();

    if broken.is_empty() {
        Vec::new()
    } else {
        vec![format!(
            "These links lead to no page a visitor can see: {}. Check the address, or that the \
             page they lead to is published.",
            broken.join(", ")
        )]
    }
}

/// The paths on the site `html` links to, without their fragments.
fn site_links(html: &str) -> BTreeSet<String> {
    let fragment = scraper::Html::parse_fragment(html);
    let selector = scraper::Selector::parse("a[href]").expect("a valid selector");

    fragment
        .select(&selector)
        .filter_map(|link| link.value().attr("href"))
        .map(str::trim)
        .filter(|href| href.starts_with('/') && !href.starts_with("//"))
        .map(|href| href.split('#').next().unwrap_or(href).to_string())
        .take(MAX_LINKS_CHECKED)
        .collect()
}

/// The text a page shows, for search.
fn plain_text(html: &str) -> String {
    scraper::Html::parse_fragment(html)
        .root_element()
        .text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn slugs_are_lowercase_words_in_segments() {
        check!(well_formed_slug("library-kits").is_ok());
        check!(well_formed_slug("training/faq").is_ok());
        check!(well_formed_slug("2026-report").is_ok());

        check!(well_formed_slug("").is_err());
        check!(well_formed_slug("-admin").is_err());
        check!(well_formed_slug("Library").is_err());
        check!(well_formed_slug("a//b").is_err());
        check!(well_formed_slug("a b").is_err());
        check!(well_formed_slug("kits-").is_err());
        check!(well_formed_slug(&"a".repeat(MAX_SLUG_CHARS + 1)).is_err());
    }

    #[test]
    fn the_plain_text_is_the_words_shown() {
        check!(
            plain_text("<h1>Kits</h1>\n<p>Borrow <b>one</b>   today.</p>")
                == "Kits Borrow one today."
        );
    }

    #[test]
    fn group_and_peer_are_markers() {
        check!(is_marker_class("group"));
        check!(is_marker_class("peer/item"));
        check!(!is_marker_class("grouping"));
    }

    #[test]
    fn a_refusal_names_every_problem() {
        let refusal = Refusal::Problems {
            problems: vec!["One.".into(), "Two.".into()],
            advice: vec!["Three.".into()],
        };

        let told = refusal.to_string();
        check!(told.contains("- One."));
        check!(told.contains("- Two."));
        check!(told.contains("Also worth improving:\n- Three."));
    }
}
