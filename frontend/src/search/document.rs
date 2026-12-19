//! What's searched of a project's or event's description: its visible text,
//! as orrery's finder reads it (`plain_text` in its
//! `src/finder/words/index.rs`, and the `about` of the shared
//! `search-words.json`).
//!
//! The full-text index can't read HTML, so the text is read here and kept
//! in `description_texts` with the description it was read from; the index
//! reads a description by that text while it's still the description stored
//! (migration 20261218192722). Every save of a description stores its text
//! ([`store_text`]), and [`keep`] fills in any that's missing or stale as the
//! frontend starts.

use anyhow::Error;
use common::{shared::db, transaction::Immediate};
use scraper::{Html, Node};
use sqlx::{Executor, Sqlite};

use crate::rewrite::Described;

/// The elements that run on into the words around them. Any other element
/// breaks words where it opens and closes, as a paragraph or a `<br>` does.
const INLINE: &[&str] = &[
    "a", "abbr", "b", "bdi", "bdo", "cite", "code", "data", "dfn", "em", "font", "i", "kbd",
    "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var",
];

/// The elements whose content isn't text anyone reads.
const UNSEEN: &[&str] = &["script", "style"];

/// What says how [`visible_text`] reads, recorded with the texts read by it,
/// so that a change to it reads every description again.
const RULE: &str = "visible text 1: inline elements run on; script and style unseen; Quill ops";

/// The key under which [`RULE`] is recorded once every text is read by it.
const READ_UNDER: &str = "description_texts_read_under";

/// How many texts are stored in one transaction while filling them in.
const BATCH: usize = 100;

/// The text of `description` a visitor reads: for Quill Delta JSON, the text
/// of its ops; for anything else, read as HTML, its text but for script and
/// style, tags and attributes dropped and entities decoded. An inline
/// element runs on into the words around it ("<b>bird</b>s" is "birds");
/// any other breaks words ("bird<br>s" is "bird s").
pub fn visible_text(description: &str) -> String {
    if let Some(text) = quill_text(description) {
        return text;
    }

    let fragment = Html::parse_fragment(description);
    let mut text = String::new();
    let mut unseen = 0usize;
    for edge in fragment.tree.root().traverse() {
        let (node, opening) = match edge {
            ego_tree::iter::Edge::Open(node) => (node, true),
            ego_tree::iter::Edge::Close(node) => (node, false),
        };
        match node.value() {
            Node::Text(words) if opening && unseen == 0 => text.push_str(words),
            Node::Element(element) => {
                let name = element.name();
                if UNSEEN.contains(&name) {
                    match opening {
                        true => unseen += 1,
                        false => unseen = unseen.saturating_sub(1),
                    }
                }
                if !INLINE.contains(&name) {
                    text.push(' ');
                }
            }
            _ => {}
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text of a Quill Delta, the "insert" strings of its ops, when
/// `description` is one.
fn quill_text(description: &str) -> Option<String> {
    let delta: serde_json::Value = serde_json::from_str(description).ok()?;
    let ops = delta.get("ops")?.as_array()?;
    Some(
        ops.iter()
            .filter_map(|op| op.get("insert")?.as_str())
            .collect(),
    )
}

/// What `description_texts.entity_type` calls `kind`.
fn entity_type(kind: Described) -> &'static str {
    match kind {
        Described::Project => "Project",
        Described::Event => "Event",
    }
}

/// Store the visible text of `description`, the description of the project
/// or event `target` of `kind`, which the index then searches it by.
pub async fn store_text<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    kind: Described,
    target: &str,
    description: &str,
) -> Result<(), Error> {
    let entity_type = entity_type(kind);
    let text = visible_text(description);
    sqlx::query!(
        "INSERT INTO description_texts (entity_type, target, source, text) VALUES (?, ?, ?, ?)
         ON CONFLICT (entity_type, target) DO UPDATE SET source = excluded.source, text = excluded.text
         WHERE source IS NOT excluded.source OR text IS NOT excluded.text",
        entity_type,
        target,
        description,
        text
    )
    .execute(executor)
    .await?;
    Ok(())
}

/// Read again every description whose text is missing or stale, or, when
/// the texts were read under another rule than [`RULE`], every description;
/// and forget the texts of what's gone. Run once at startup.
pub async fn keep() {
    if let Err(e) = keep_texts().await {
        tracing::error!("Could not keep the searched description texts: {e}");
    }
}

async fn keep_texts() -> Result<(), Error> {
    let every = common::misc::get::<String>(READ_UNDER).await?.as_deref() != Some(RULE);

    let stale = sqlx::query!(
        r#"SELECT 'Project' AS "entity_type!: String", project_id AS "target!: String",
                  description AS "description!: String"
           FROM projects p
           WHERE ?1 OR NOT EXISTS (SELECT 1 FROM description_texts t
                                   WHERE t.entity_type = 'Project' AND t.target = p.project_id
                                     AND t.source = p.description)
           UNION ALL
           SELECT 'Event', event_id, description
           FROM events ev
           WHERE ?1 OR NOT EXISTS (SELECT 1 FROM description_texts t
                                   WHERE t.entity_type = 'Event' AND t.target = ev.event_id
                                     AND t.source = ev.description)"#,
        every
    )
    .fetch_all(db())
    .await?;

    let read = stale.len();
    for batch in stale.chunks(BATCH) {
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;
        for row in batch {
            let kind = match row.entity_type.as_str() {
                "Event" => Described::Event,
                _ => Described::Project,
            };
            store_text(&mut tx, kind, &row.target, &row.description).await?;
        }
        tx.commit().await?;
    }

    sqlx::query!(
        "DELETE FROM description_texts
         WHERE (entity_type = 'Project'
                AND target NOT IN (SELECT project_id FROM projects))
            OR (entity_type = 'Event' AND target NOT IN (SELECT event_id FROM events))"
    )
    .execute(db())
    .await?;

    if every {
        common::misc::set(READ_UNDER, RULE.to_owned()).await?;
    }
    if read > 0 {
        tracing::info!("Read the searched text of {read} descriptions");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_description_is_searched_by_what_a_visitor_reads() {
        check!(
            visible_text(
                r#"<p>Count <strong>bird</strong>s &amp; <a href="https://x.org/span">bees</a>.</p><p>Then rest.</p>"#
            ) == "Count birds & bees. Then rest."
        );
        // Every element but an inline one breaks words.
        check!(visible_text("bird<br>s") == "bird s");
        check!(visible_text("<li>owl</li><li>hawk</li>") == "owl hawk");
        check!(visible_text("a&nbsp;b") == "a b");
        // What isn't seen isn't searched.
        check!(visible_text("<style>.x{}</style>Seen<script>hidden()</script>") == "Seen");
        // Plain text is itself.
        check!(visible_text("Just\nwords") == "Just words");
    }

    #[test]
    fn a_quill_description_is_its_ops_text() {
        check!(
            visible_text(
                r#"{"ops":[{"insert":"Count "},{"insert":{"image":"x"}},{"insert":"bees"}]}"#
            ) == "Count bees"
        );
    }

    #[tokio::test]
    async fn a_description_is_searched_by_its_stored_text_while_it_stands() {
        use crate::search::fixtures::{add_project, update};

        let pool = crate::test_db::database(None).await;
        add_project(
            &pool,
            "html",
            "Garden",
            "description = '<p>Look for <span>moths</span></p>'",
        )
        .await;
        let found = |term: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, String>(
                    "SELECT entity_id FROM entities_fts WHERE entities_fts MATCH ?",
                )
                .bind(term)
                .fetch_all(&pool)
                .await
                .unwrap()
            }
        };

        // As stored, until its text is.
        check!(found("span").await == ["html"]);

        store_text(
            &pool,
            Described::Project,
            "html",
            "<p>Look for <span>moths</span></p>",
        )
        .await
        .unwrap();
        check!(found("span").await.is_empty());
        check!(found("moths").await == ["html"]);

        // A new description is searched as stored until its text is.
        update(
            &pool,
            "projects",
            "project_id",
            "html",
            "description = 'Owls <em>only</em>'",
        )
        .await;
        check!(found("em").await == ["html"]);
        store_text(&pool, Described::Project, "html", "Owls <em>only</em>")
            .await
            .unwrap();
        check!(found("em").await.is_empty());
        check!(found("owls").await == ["html"]);
    }

    #[tokio::test]
    async fn what_is_searched_has_no_apostrophes() {
        use crate::search::fixtures::add_project;

        let pool = crate::test_db::database(None).await;
        add_project(&pool, "kids", "Children’s survey", "goal = 'Ask O''Brien'").await;

        for term in ["childrens", "obrien"] {
            let found: Vec<String> =
                sqlx::query_scalar("SELECT entity_id FROM entities_fts WHERE entities_fts MATCH ?")
                    .bind(term)
                    .fetch_all(&pool)
                    .await
                    .unwrap();
            check!(found == ["kids"], "{term}");
        }
    }
}
