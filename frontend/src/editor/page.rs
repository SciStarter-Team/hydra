//! The pages content editors' assistants write, and their revisions.
//!
//! A page is shown at the address its entity gives it
//! ([`EntityKind::EditorPage`]), and is a sequence of revisions, of which it
//! names two: its head, the latest saved, which its editors see as its draft,
//! and its live revision, which its visitors see while its entity is
//! published. Saving makes a new head; publishing makes the head live. A
//! revision is never changed, so any can be restored, by saving a copy of it
//! as a new head.

use std::collections::BTreeSet;

use anyhow::{Error, anyhow};
use common::{timestring::TimeString, transaction::Immediate};
use serde::{Deserialize, Serialize};
use ulid::Ulid;

use super::{condition::Condition, metadata::PageType};
use crate::{
    db,
    entity::{Entity, EntityKind},
    peering::LoadStorePeered,
};

/// One saved state of a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub revision_id: Ulid,
    pub page_id: Ulid,
    pub title: String,
    /// The summary search engines and shared links show.
    pub description: String,
    /// The picture shown when the page is shared, and its description.
    pub image: Option<String>,
    pub image_alt: Option<String>,
    /// What kind of page it is to search engines.
    pub page_type: PageType,
    /// Whether search engines, and the site's own search, may list it.
    pub indexable: bool,
    /// Who wrote it, for an article.
    pub author: Option<String>,
    /// The page's body, checked and cleaned ([`super::markup`]).
    pub html: String,
    /// Its plain text, for search.
    pub text: String,
    /// Its Tailwind utilities ([`super::style`]).
    pub css: String,
    /// The conditions parts of it are shown under.
    pub conditions: BTreeSet<Condition>,
    pub saved_by: Option<Ulid>,
    /// The assistant it was saved through.
    pub via: String,
    /// What changed, in the words of whoever changed it.
    pub note: Option<String>,
}

impl Revision {
    /// When it was saved.
    pub fn saved(&self) -> TimeString {
        saved_at(self.revision_id)
    }

    /// Whether it shows what `other` shows, and says the same of itself.
    pub fn same_content(&self, other: &Revision) -> bool {
        self.title == other.title
            && self.description == other.description
            && self.image == other.image
            && self.image_alt == other.image_alt
            && self.page_type == other.page_type
            && self.indexable == other.indexable
            && self.author == other.author
            && self.html == other.html
    }

    pub async fn load(revision_id: Ulid) -> Result<Option<Revision>, Error> {
        let id = revision_id.to_string();
        let row = sqlx::query_as!(
            RevisionRow,
            r#"SELECT revision_id, page_id, title, description, image, image_alt, page_type,
                      indexable AS "indexable: bool", author, html, text, css,
                      conditions, saved_by, via, note
               FROM editor_page_revisions WHERE revision_id = ?"#,
            id
        )
        .fetch_optional(db())
        .await?;

        row.map(Revision::try_from).transpose()
    }

    /// Record it, if it is not recorded already.
    async fn save(&self, tx: &mut Immediate) -> Result<(), Error> {
        let revision_id = self.revision_id.to_string();
        let page_id = self.page_id.to_string();
        let conditions = self
            .conditions
            .iter()
            .map(Condition::class)
            .collect::<Vec<_>>()
            .join("\n");
        let saved_by = self.saved_by.map(|id| id.to_string());
        let page_type = self.page_type.name();

        sqlx::query!(
            r#"INSERT INTO editor_page_revisions
                 (revision_id, page_id, title, description, image, image_alt, page_type,
                  indexable, author, html, text, css, conditions, saved_by, via, note)
               VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
               ON CONFLICT (revision_id) DO NOTHING"#,
            revision_id,
            page_id,
            self.title,
            self.description,
            self.image,
            self.image_alt,
            page_type,
            self.indexable,
            self.author,
            self.html,
            self.text,
            self.css,
            conditions,
            saved_by,
            self.via,
            self.note,
        )
        .execute(&mut *tx)
        .await?;

        Ok(())
    }
}

/// When the revision `revision_id` was saved, which its id records.
fn saved_at(revision_id: Ulid) -> TimeString {
    jiff::Timestamp::from_millisecond(revision_id.timestamp_ms() as i64)
        .map(TimeString::from)
        .unwrap_or_else(|_| TimeString::now())
}

struct RevisionRow {
    revision_id: String,
    page_id: String,
    title: String,
    description: String,
    image: Option<String>,
    image_alt: Option<String>,
    page_type: String,
    indexable: bool,
    author: Option<String>,
    html: String,
    text: String,
    css: String,
    conditions: String,
    saved_by: Option<String>,
    via: String,
    note: Option<String>,
}

impl TryFrom<RevisionRow> for Revision {
    type Error = Error;

    fn try_from(row: RevisionRow) -> Result<Self, Error> {
        Ok(Revision {
            revision_id: row.revision_id.parse()?,
            page_id: row.page_id.parse()?,
            title: row.title,
            description: row.description,
            image: row.image,
            image_alt: row.image_alt,
            page_type: row.page_type.parse()?,
            indexable: row.indexable,
            author: row.author,
            html: row.html,
            text: row.text,
            css: row.css,
            conditions: row
                .conditions
                .lines()
                .map(Condition::from_class)
                .collect::<Result<_, _>>()
                .map_err(|problem| anyhow!(problem))?,
            saved_by: row.saved_by.map(|id| id.parse()).transpose()?,
            via: row.via,
            note: row.note,
        })
    }
}

/// A revision as a page's history lists it.
#[derive(Debug, Clone)]
pub struct RevisionSummary {
    pub revision_id: Ulid,
    pub title: String,
    pub saved: TimeString,
    pub saved_by: Option<Ulid>,
    pub via: String,
    pub note: Option<String>,
}

/// A page: the revisions it shows its editors and its visitors.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorPage {
    pub page_id: Ulid,
    pub created: TimeString,
    /// When it was first published.
    pub first_published: Option<TimeString>,
    /// The latest revision.
    pub head: Revision,
    /// The revision visitors see while the page is published.
    pub live: Option<Revision>,
}

impl EditorPage {
    /// A page whose only revision is `first`.
    pub fn new(first: Revision) -> EditorPage {
        EditorPage {
            page_id: first.page_id,
            created: TimeString::now(),
            first_published: None,
            head: first,
            live: None,
        }
    }

    /// Whether its head has not been published.
    pub fn has_unpublished_changes(&self) -> bool {
        self.live
            .as_ref()
            .is_none_or(|live| live.revision_id != self.head.revision_id)
    }

    /// The entity that gives it its address.
    pub async fn entity(&self) -> Result<Entity, Error> {
        Entity::page_of(EntityKind::EditorPage, self.page_id)
            .await?
            .ok_or_else(|| anyhow!("page {} has no address", self.page_id))
    }

    /// The page at `slug`, if an editor page is there.
    pub async fn at(slug: &str) -> Result<Option<(Entity, EditorPage)>, Error> {
        let Ok(entity) = Entity::load(slug.to_string()).await else {
            return Ok(None);
        };
        if *entity.kind() != EntityKind::EditorPage {
            return Ok(None);
        }
        let page_id = entity
            .target()
            .as_ulid()
            .ok_or_else(|| anyhow!("the page at {slug} names no page"))?;

        Ok(Some((entity, EditorPage::load(page_id).await?)))
    }

    /// Every page, with its address, most recently changed first.
    pub async fn all() -> Result<Vec<(Entity, EditorPage)>, Error> {
        let slugs = sqlx::query_scalar!(
            r#"SELECT e.slug AS "slug!"
               FROM entities e JOIN editor_pages p ON p.page_id = e.target
               WHERE e.kind = 'EditorPage'
               ORDER BY p.head DESC"#
        )
        .fetch_all(db())
        .await?;

        let mut pages = Vec::with_capacity(slugs.len());
        for slug in slugs {
            if let Some(page) = EditorPage::at(&slug).await? {
                pages.push(page);
            }
        }

        Ok(pages)
    }

    /// Its revisions, newest first.
    pub async fn history(&self) -> Result<Vec<RevisionSummary>, Error> {
        let page_id = self.page_id.to_string();
        let rows = sqlx::query!(
            r#"SELECT revision_id, title, saved_by, via, note
               FROM editor_page_revisions WHERE page_id = ?
               ORDER BY revision_id DESC"#,
            page_id
        )
        .fetch_all(db())
        .await?;

        rows.into_iter()
            .map(|row| {
                let revision_id: Ulid = row.revision_id.parse()?;
                Ok(RevisionSummary {
                    revision_id,
                    title: row.title,
                    saved: saved_at(revision_id),
                    saved_by: row.saved_by.map(|id| id.parse()).transpose()?,
                    via: row.via,
                    note: row.note,
                })
            })
            .collect()
    }
}

impl LoadStorePeered for EditorPage {
    type DatabaseKey = Ulid;

    const GROUP: &str = "editor_page";

    async fn read_from_database(page_id: Ulid) -> Result<Self, Error> {
        let id = page_id.to_string();
        let row = sqlx::query!(
            r#"SELECT head, live, created, first_published FROM editor_pages WHERE page_id = ?"#,
            id
        )
        .fetch_one(db())
        .await?;

        let head = Revision::load(row.head.parse()?)
            .await?
            .ok_or_else(|| anyhow!("page {page_id} names a head revision it lacks"))?;
        let live = match row.live {
            Some(live) => Some(
                Revision::load(live.parse()?)
                    .await?
                    .ok_or_else(|| anyhow!("page {page_id} names a live revision it lacks"))?,
            ),
            None => None,
        };

        Ok(EditorPage {
            page_id,
            created: TimeString::try_from(row.created)?,
            first_published: row.first_published.map(TimeString::try_from).transpose()?,
            head,
            live,
        })
    }

    /// The page is saved with the revisions it names, so that a peer that
    /// receives it never has a page naming a revision it lacks.
    async fn save_to_database(&self) -> Result<(), Error> {
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

        self.head.save(&mut tx).await?;
        if let Some(live) = &self.live {
            live.save(&mut tx).await?;
        }

        let page_id = self.page_id.to_string();
        let head = self.head.revision_id.to_string();
        let live = self.live.as_ref().map(|live| live.revision_id.to_string());

        sqlx::query!(
            r#"INSERT INTO editor_pages (page_id, head, live, created, first_published)
               VALUES (?, ?, ?, ?, ?)
               ON CONFLICT (page_id) DO UPDATE SET
                 head = excluded.head,
                 live = excluded.live,
                 first_published = excluded.first_published"#,
            page_id,
            head,
            live,
            self.created,
            self.first_published,
        )
        .execute(&mut tx)
        .await?;

        tx.commit().await?;

        Ok(())
    }
}
