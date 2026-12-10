//! A message box's folders, as a project's Messages tab lists them: the
//! conversations in which the box (a project's, an event's, anyone's) was
//! written to, and those in which it wrote, a page at a time.
//!
//! A row is a conversation with one correspondent, dated by the latest
//! message in the folder's direction. The messages are read from the
//! `direct_messages` view, the one account of who sent what to whom: a
//! folder of what was received shows only what was delivered; one of what
//! was sent shows everything sent, waiting for review and refused too, as
//! orrery's Sent does, but what was removed once delivered. The reader
//! names the correspondents.

use anyhow::Result;
use async_nats::service::Request;
use common::{
    message::forum::{
        BOX_FOLDER_PAGE, BoxConversation, BoxFolder, BoxFolderQuery, BoxFolderResponse, Delivery,
        RECENT_DAYS,
    },
    shared::db,
};
use jiff::{Timestamp, ToSpan};
use sqlx::SqlitePool;

pub async fn folder(req: &Request) -> Result<BoxFolderResponse> {
    let query: BoxFolderQuery = flexbuffers::from_slice(&req.message.payload)?;
    let page = folder_page(db(), &query, Timestamp::now()).await?;

    Ok(BoxFolderResponse {
        conversations: page
            .rows
            .into_iter()
            .filter_map(FolderRow::conversation)
            .collect(),
        more: page.more,
        unread: page.unread,
    })
}

struct FolderRow {
    topic_id: String,
    correspondent: String,
    subject: String,
    when: String,
    seen: bool,

    /// The latest message's post's.
    approved: bool,
    deleted: bool,
}

impl FolderRow {
    fn conversation(self) -> Option<BoxConversation> {
        Some(BoxConversation {
            topic_id: self.topic_id.parse().ok()?,
            correspondent_id: self.correspondent.parse().ok()?,
            subject: self.subject,
            when: self.when,
            seen: self.seen,
            delivery: Delivery::of(self.approved, self.deleted),
        })
    }
}

struct FolderPage {
    rows: Vec<FolderRow>,
    more: bool,
    unread: i64,
}

/// The page `query` asks for, as of `now`, its correspondents unnamed.
async fn folder_page(
    pool: &SqlitePool,
    query: &BoxFolderQuery,
    now: Timestamp,
) -> Result<FolderPage> {
    let box_id = query.box_id.to_string();
    let since = (now - (RECENT_DAYS * 24).hours()).to_string();
    let limit = i64::from(query.limit.min(BOX_FOLDER_PAGE));
    let fetch = limit + 1;
    let offset = i64::from(query.offset);

    // Each row is grouped from a conversation's messages to or from one
    // correspondent. In the Sent folder, `approved` and `deleted` are read
    // bare beside the MAX: SQLite takes such a column from the row holding
    // the maximum, so they are the latest message's.
    let mut rows = match query.folder {
        BoxFolder::Received => {
            sqlx::query_as!(
                FolderRow,
                r#"SELECT m."topic_id" AS "topic_id!: String",
                          m."sender_id" AS "correspondent!: String",
                          t."title" AS "subject!: String",
                          MAX(p."created_at") AS "when!: String",
                          COALESCE(ms."seen", 0) <> 0 AS "seen!: bool",
                          TRUE AS "approved!: bool",
                          FALSE AS "deleted!: bool"
                   FROM "direct_messages" m
                   JOIN "posts" p ON p."post_id" = m."post_id"
                   JOIN "topics" t ON t."topic_id" = m."topic_id"
                   LEFT JOIN "message_status" ms
                     ON ms."user_id" = ?1 AND ms."topic_id" = m."topic_id"
                   WHERE m."recipient_id" = ?1 AND m."delivered" AND t."is_deleted" = 0
                   GROUP BY m."topic_id", m."sender_id"
                   HAVING ?2 OR COALESCE(ms."seen", 0) = 0
                       OR unixepoch(MAX(p."created_at")) >= unixepoch(?3)
                   ORDER BY unixepoch(MAX(p."created_at")) DESC, m."topic_id" DESC
                   LIMIT ?4 OFFSET ?5"#,
                box_id,
                query.older,
                since,
                fetch,
                offset,
            )
            .fetch_all(pool)
            .await?
        }
        BoxFolder::Sent => {
            sqlx::query_as!(
                FolderRow,
                r#"SELECT m."topic_id" AS "topic_id!: String",
                          m."recipient_id" AS "correspondent!: String",
                          t."title" AS "subject!: String",
                          MAX(p."created_at") AS "when!: String",
                          TRUE AS "seen!: bool",
                          p."approved" <> 0 AS "approved!: bool",
                          p."is_deleted" <> 0 AS "deleted!: bool"
                   FROM "direct_messages" m
                   JOIN "posts" p ON p."post_id" = m."post_id"
                   JOIN "topics" t ON t."topic_id" = m."topic_id"
                   WHERE m."sender_id" = ?1 AND (p."is_deleted" = 0 OR p."approved" = 0)
                     AND t."is_deleted" = 0
                   GROUP BY m."topic_id", m."recipient_id"
                   HAVING ?2 OR unixepoch(MAX(p."created_at")) >= unixepoch(?3)
                   ORDER BY unixepoch(MAX(p."created_at")) DESC, m."topic_id" DESC
                   LIMIT ?4 OFFSET ?5"#,
                box_id,
                query.older,
                since,
                fetch,
                offset,
            )
            .fetch_all(pool)
            .await?
        }
    };

    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);

    let unread = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "unread!: i64" FROM (
             SELECT 1
             FROM "direct_messages" m
             JOIN "topics" t ON t."topic_id" = m."topic_id"
             LEFT JOIN "message_status" ms
               ON ms."user_id" = ?1 AND ms."topic_id" = m."topic_id"
             WHERE m."recipient_id" = ?1 AND m."delivered" AND t."is_deleted" = 0
               AND COALESCE(ms."seen", 0) = 0
             GROUP BY m."topic_id", m."sender_id")"#,
        box_id,
    )
    .fetch_one(pool)
    .await?;

    Ok(FolderPage { rows, more, unread })
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use ulid::Ulid;

    use super::*;

    const PROJECT: &str = "01HZZZZZZZZZZZZZZZZZZZPR0J";
    const ADA: &str = "01HZZZZZZZZZZZZZZZZZZZZADA";
    const BEA: &str = "01HZZZZZZZZZZZZZZZZZZZZBEA";

    async fn migrated() -> SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        pool
    }

    /// A conversation `author` began in `owner`'s inbox, about `subject`.
    async fn conversation(pool: &SqlitePool, owner: &str, author: &str, subject: &str) -> String {
        sqlx::query(
            r#"INSERT INTO "forums" ("forum_id", "slug", "name", "created_at")
               VALUES (?1, 'inbox-' || ?1, 'Inbox', '2026-01-01T00:00:00Z')
               ON CONFLICT DO NOTHING"#,
        )
        .bind(owner)
        .execute(pool)
        .await
        .unwrap();
        let topic = Ulid::new().to_string();
        sqlx::query(
            r#"INSERT INTO "topics" ("topic_id", "forum_id", "title", "content", "author_id", "created_at")
               VALUES (?, ?, ?, '', ?, '2026-01-01T00:00:00Z')"#,
        )
        .bind(&topic)
        .bind(owner)
        .bind(subject)
        .bind(author)
        .execute(pool)
        .await
        .unwrap();
        topic
    }

    /// A message by `author` in `topic`, at `at`, approved or not, refused
    /// or not.
    async fn message(
        pool: &SqlitePool,
        topic: &str,
        author: &str,
        at: &str,
        approved: bool,
        deleted: bool,
    ) {
        sqlx::query(
            r#"INSERT INTO "posts" ("post_id", "topic_id", "content", "author_id", "created_at", "approved", "is_deleted")
               VALUES (?, ?, 'Hello', ?, ?, ?, ?)"#,
        )
        .bind(Ulid::new().to_string())
        .bind(topic)
        .bind(author)
        .bind(at)
        .bind(approved)
        .bind(deleted)
        .execute(pool)
        .await
        .unwrap();
    }

    fn query(folder: BoxFolder, older: bool) -> BoxFolderQuery {
        BoxFolderQuery {
            box_id: PROJECT.parse().unwrap(),
            folder,
            older,
            offset: 0,
            limit: 10,
        }
    }

    fn now() -> Timestamp {
        "2026-12-07T12:00:00Z".parse().unwrap()
    }

    async fn subjects(pool: &SqlitePool, query: BoxFolderQuery) -> Vec<String> {
        folder_page(pool, &query, now())
            .await
            .unwrap()
            .rows
            .into_iter()
            .map(|row| row.subject)
            .collect()
    }

    #[tokio::test]
    async fn the_inbox_holds_what_reached_the_box_and_sent_what_it_sent() {
        let pool = migrated().await;
        // Ada wrote to the project, which answered; Bea's message to it waits
        // for review; the project wrote to Bea first in another, and one of
        // its messages there was removed once delivered.
        let asked = conversation(&pool, PROJECT, ADA, "A question").await;
        message(&pool, &asked, ADA, "2026-12-01T00:00:00Z", true, false).await;
        message(&pool, &asked, PROJECT, "2026-12-02T00:00:00Z", true, false).await;
        let held = conversation(&pool, PROJECT, BEA, "Held").await;
        message(&pool, &held, BEA, "2026-12-03T00:00:00Z", false, false).await;
        let told = conversation(&pool, BEA, PROJECT, "News").await;
        message(&pool, &told, PROJECT, "2026-12-04T00:00:00Z", true, false).await;
        message(&pool, &told, PROJECT, "2026-12-05T00:00:00Z", true, true).await;

        check!(subjects(&pool, query(BoxFolder::Received, true)).await == ["A question"]);
        let sent = folder_page(&pool, &query(BoxFolder::Sent, true), now())
            .await
            .unwrap();
        let sent: Vec<(&str, &str, &str)> = sent
            .rows
            .iter()
            .map(|row| {
                (
                    row.subject.as_str(),
                    row.correspondent.as_str(),
                    row.when.as_str(),
                )
            })
            .collect();
        check!(
            sent == [
                ("News", BEA, "2026-12-04T00:00:00Z"),
                ("A question", ADA, "2026-12-02T00:00:00Z"),
            ]
        );
    }

    #[tokio::test]
    async fn recent_lists_hold_the_last_fortnight_and_whatever_is_unread() {
        let pool = migrated().await;
        let old_unread = conversation(&pool, PROJECT, ADA, "Old, unread").await;
        message(&pool, &old_unread, ADA, "2026-10-01T00:00:00Z", true, false).await;
        let old_read = conversation(&pool, PROJECT, BEA, "Old, read").await;
        message(&pool, &old_read, BEA, "2026-10-02T00:00:00Z", true, false).await;
        sqlx::query(
            r#"INSERT INTO "message_status" ("user_id", "topic_id", "seen") VALUES (?, ?, 1)"#,
        )
        .bind(PROJECT)
        .bind(&old_read)
        .execute(&pool)
        .await
        .unwrap();
        let recent = conversation(&pool, PROJECT, BEA, "Recent").await;
        message(&pool, &recent, BEA, "2026-12-01T00:00:00Z", true, false).await;

        check!(
            subjects(&pool, query(BoxFolder::Received, false)).await == ["Recent", "Old, unread"]
        );
        check!(
            subjects(&pool, query(BoxFolder::Received, true)).await
                == ["Recent", "Old, read", "Old, unread"]
        );
        let page = folder_page(&pool, &query(BoxFolder::Received, false), now())
            .await
            .unwrap();
        check!(page.unread == 2);
        check!(page.rows[0].seen == false);

        let answered = conversation(&pool, BEA, PROJECT, "Long ago").await;
        message(
            &pool,
            &answered,
            PROJECT,
            "2026-10-01T00:00:00Z",
            true,
            false,
        )
        .await;
        check!(
            subjects(&pool, query(BoxFolder::Sent, false))
                .await
                .is_empty()
        );
        check!(subjects(&pool, query(BoxFolder::Sent, true)).await == ["Long ago"]);
    }

    #[tokio::test]
    async fn a_sent_conversation_stands_with_review_as_its_latest_message_does() {
        let pool = migrated().await;
        let first = conversation(&pool, ADA, PROJECT, "Waiting").await;
        message(&pool, &first, PROJECT, "2026-12-01T00:00:00Z", true, false).await;
        message(&pool, &first, PROJECT, "2026-12-02T00:00:00Z", false, false).await;
        let second = conversation(&pool, BEA, PROJECT, "Delivered").await;
        message(
            &pool,
            &second,
            PROJECT,
            "2026-11-30T00:00:00Z",
            false,
            false,
        )
        .await;
        message(&pool, &second, PROJECT, "2026-12-01T00:00:00Z", true, false).await;
        let third = conversation(&pool, PROJECT, ADA, "Refused").await;
        message(&pool, &third, PROJECT, "2026-11-29T00:00:00Z", false, true).await;

        let page = folder_page(&pool, &query(BoxFolder::Sent, true), now())
            .await
            .unwrap();
        let delivery: Vec<(String, Delivery)> = page
            .rows
            .into_iter()
            .filter_map(FolderRow::conversation)
            .map(|conversation| (conversation.subject, conversation.delivery))
            .collect();
        check!(
            delivery
                == [
                    ("Waiting".to_owned(), Delivery::Pending),
                    ("Delivered".to_owned(), Delivery::Delivered),
                    ("Refused".to_owned(), Delivery::Refused),
                ]
        );
    }

    #[tokio::test]
    async fn a_folder_comes_in_pages() {
        let pool = migrated().await;
        for day in 1..=3 {
            let topic = conversation(&pool, PROJECT, ADA, &format!("Day {day}")).await;
            message(
                &pool,
                &topic,
                ADA,
                &format!("2026-12-0{day}T00:00:00Z"),
                true,
                false,
            )
            .await;
        }
        let mut query = BoxFolderQuery {
            limit: 2,
            ..query(BoxFolder::Received, true)
        };
        let first = folder_page(&pool, &query, now()).await.unwrap();
        check!(first.more);
        check!(
            first
                .rows
                .iter()
                .map(|row| row.subject.as_str())
                .collect::<Vec<_>>()
                == ["Day 3", "Day 2"]
        );
        query.offset = 2;
        let second = folder_page(&pool, &query, now()).await.unwrap();
        check!(!second.more);
        check!(
            second
                .rows
                .iter()
                .map(|row| row.subject.as_str())
                .collect::<Vec<_>>()
                == ["Day 1"]
        );
    }
}
