//! Telling people by email that a message has been delivered to them, as
//! orrery's `Message.deliver` does.
//!
//! Whatever delivers a message says that a notice of it is owed ([`owe`]), in
//! the transaction that delivers it, and [`worker`] sends what is owed. So a
//! delivery never waits on an email, or fails for one, and one notice goes out
//! for each however many messages are delivered together.
//!
//! The copies the sync makes of orrery's messages are never owed one: orrery
//! tells their recipients itself. Nothing else here depends on the cutover,
//! since the emailer sends nothing until hydra is the primary
//! (`common::primary`).

use std::{sync::LazyLock, time::Duration};

use anyhow::{Result, anyhow};
use common::{
    message::{
        dashboard::EntityMailbox,
        email::{EmailRecipient, SendEmailRequest, SendEmailResponse, noreply_reply_to},
    },
    service::request,
    shared::db,
    timestring::TimeString,
    transaction::Immediate,
};
use jiff::{SignedDuration, Timestamp};
use sqlx::SqlitePool;
use tokio::sync::Notify;
use ulid::Ulid;

use crate::messaging::{NameAudience, resolve_participant_name};

/// How long the worker sleeps when nobody wakes it, before trying again to
/// send what it couldn't.
const RETRY_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// How long sending one notice may take. A request to another service waits
/// for as long as it goes unanswered, and one lost when that service stopped
/// would otherwise hold up the worker for good.
const SEND_LIMIT: Duration = Duration::from_secs(60);

/// How many notices are read at a time.
const PAGE: i64 = 100;

/// How many notices in a row may fail before the worker takes whatever they
/// depend on to be down, and leaves the rest for later.
const MOST_FAILURES: u32 = 5;

/// How long a notice is worth sending.
const WORTH_SENDING: SignedDuration = SignedDuration::from_hours(48);

/// What the emailer counts these under, as orrery's does.
const OPEN_LABEL: &str = "message-notification";

/// Wakes [`worker`] when a notice is owed.
static OWED: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Say that the recipient of the message `post_id`, which `tx` delivers, is to
/// be told of it. [`wake`] the worker once `tx` is committed.
pub(crate) async fn owe(tx: &mut Immediate, post_id: &str) -> Result<()> {
    let now = TimeString::now().to_string();

    sqlx::query!(
        r#"INSERT INTO "delivery_notices" ("post_id", "owed_since") VALUES (?, ?)
           ON CONFLICT ("post_id") DO NOTHING"#,
        post_id,
        now,
    )
    .execute(&mut *tx)
    .await?;

    Ok(())
}

/// Have the worker send what is owed now.
pub(crate) fn wake() {
    OWED.notify_one();
}

/// The one task that sends what is owed. Runs for the life of the service.
pub async fn worker() {
    loop {
        if let Err(err) = send_owed().await {
            tracing::error!("Message notices not sent, will retry: {err:#}");
        }

        let _ = tokio::time::timeout(RETRY_INTERVAL, OWED.notified()).await;
    }
}

/// A message whose recipient is to be told of it.
#[derive(Debug)]
struct Notice {
    post_id: String,
    owed_since: String,
    topic_id: String,
    subject: String,
    body: String,
    sender_id: String,
    recipient_id: String,
    /// One copy of a message sent to many.
    bulk: bool,
}

/// Send every notice owed, the earliest message's first. One that can't be
/// sent is left for later, unless it's no longer worth sending.
async fn send_owed() -> Result<()> {
    let db = db();
    forget_undelivered(db).await?;

    let mut after = String::new();
    let mut failures = 0;

    loop {
        let notices = owed(db, &after).await?;
        let Some(last) = notices.last() else {
            return Ok(());
        };
        after = last.post_id.clone();

        for notice in notices {
            let sent = tokio::time::timeout(SEND_LIMIT, notice.send())
                .await
                .unwrap_or_else(|_| Err(anyhow!("no answer within {SEND_LIMIT:?}")));

            match sent {
                Ok(()) => {
                    failures = 0;
                    settle(db, &notice.post_id).await?;
                }
                Err(err) if notice.is_stale(Timestamp::now()) => {
                    tracing::error!(post_id = %notice.post_id, "Message notice given up on: {err:#}");
                    settle(db, &notice.post_id).await?;
                }
                Err(err) => {
                    tracing::warn!(post_id = %notice.post_id, "Message notice not sent: {err:#}");
                    failures += 1;
                    if failures == MOST_FAILURES {
                        return Err(err);
                    }
                }
            }
        }
    }
}

/// Drop the notices of messages that have been refused or removed since they
/// were delivered.
async fn forget_undelivered(pool: &SqlitePool) -> Result<()> {
    sqlx::query!(
        r#"DELETE FROM "delivery_notices"
           WHERE NOT EXISTS (SELECT 1 FROM "direct_messages" m
                             WHERE m."post_id" = "delivery_notices"."post_id" AND m."delivered")"#
    )
    .execute(pool)
    .await?;

    Ok(())
}

/// A page of the notices owed, from after the message `after`.
async fn owed(pool: &SqlitePool, after: &str) -> Result<Vec<Notice>> {
    Ok(sqlx::query_as!(
        Notice,
        r#"SELECT n."post_id", n."owed_since", p."topic_id",
                  t."title" AS "subject", p."content" AS "body",
                  m."sender_id" AS "sender_id!: String",
                  m."recipient_id" AS "recipient_id!: String",
                  p."batch" IS NOT NULL AS "bulk!: bool"
           FROM "delivery_notices" n
           JOIN "posts" p ON p."post_id" = n."post_id"
           JOIN "topics" t ON t."topic_id" = p."topic_id"
           JOIN "direct_messages" m ON m."post_id" = n."post_id"
           WHERE n."post_id" > ?
           ORDER BY n."post_id"
           LIMIT ?"#,
        after,
        PAGE,
    )
    .fetch_all(pool)
    .await?)
}

/// Nothing more is owed for the message `post_id`.
async fn settle(pool: &SqlitePool, post_id: &str) -> Result<()> {
    sqlx::query!(
        r#"DELETE FROM "delivery_notices" WHERE "post_id" = ?"#,
        post_id
    )
    .execute(pool)
    .await?;

    Ok(())
}

impl Notice {
    fn is_stale(&self, now: Timestamp) -> bool {
        self.owed_since
            .parse::<Timestamp>()
            .is_ok_and(|since| now.duration_since(since) > WORTH_SENDING)
    }

    /// Hand the email to the emailer. Someone with no address to tell is owed
    /// nothing more.
    async fn send(&self) -> Result<()> {
        let mailbox: Option<EntityMailbox> =
            request("frontend.entity.mailbox", &self.recipient_id).await?;
        let sender = resolve_participant_name(&self.sender_id, NameAudience::Correspondent)
            .await
            .ok_or_else(|| anyhow!("its sender {} has no name", self.sender_id))?;

        let Some(email) = self.email(&sender, mailbox)? else {
            return Ok(());
        };

        request::<SendEmailResponse>("emailer.send", email).await?;

        Ok(())
    }

    /// The email, to the project or event whose `mailbox` the message is in,
    /// or to the user it was sent to when it is in no such box. `None` when
    /// there is nobody to send it to.
    ///
    /// What people wrote goes in as merge values, which the emailer escapes.
    /// An answer to the email would reach nobody, so it says where to answer,
    /// and its Reply-To keeps answers out of staff's inbox. Its unsubscribe
    /// link turns off a user's "Email me when I receive a message".
    fn email(
        &self,
        sender: &str,
        mailbox: Option<EntityMailbox>,
    ) -> Result<Option<SendEmailRequest>> {
        let (recipients, path, to, answering) = match mailbox {
            Some(mailbox) => (
                mailbox.recipients,
                mailbox.path,
                Some(mailbox.name),
                " You will need to sign in with an account that manages {{RECIPIENT}}.",
            ),
            None => (
                vec![EmailRecipient::UserId(Ulid::from_string(
                    &self.recipient_id,
                )?)],
                "/dashboard/messages".to_string(),
                None,
                "",
            ),
        };

        if recipients.is_empty() {
            return Ok(None);
        }

        let (subject, opening) = if to.is_some() {
            (
                "{{SENDER}} sent {{RECIPIENT}} a message: {{SUBJECT}}",
                "<strong>{{SENDER}}</strong> sent <strong>{{RECIPIENT}}</strong> a message on SciStarter:",
            )
        } else {
            (
                "{{SENDER}} sent you a message: {{SUBJECT}}",
                "<strong>{{SENDER}}</strong> sent you a message on SciStarter:",
            )
        };

        Ok(Some(SendEmailRequest {
            subject: subject.to_string(),
            template_html: format!(
                "<p>{opening}</p>\
                 <p><strong>{{{{SUBJECT}}}}</strong></p>\
                 <blockquote>{{{{BODY}}}}</blockquote>\
                 <p><a href=\"{{{{CONVERSATION_URL}}}}\">Read and reply on SciStarter</a>.{answering}</p>\
                 <p><em>Please don't reply to this email: {{{{SENDER}}}} would not receive it.</em></p>"
            ),
            recipients,
            data_sets: Vec::new(),
            additional_data: Some(vec![
                ("SENDER".to_string(), sender.to_string()),
                ("RECIPIENT".to_string(), to.unwrap_or_default()),
                ("SUBJECT".to_string(), self.subject.clone()),
                ("BODY".to_string(), self.body.clone()),
                (
                    "CONVERSATION_URL".to_string(),
                    format!("https://{}{path}/{}", env!("DOMAIN"), self.topic_id),
                ),
            ]),
            reply_to: noreply_reply_to(true),
            no_unsubscribe: false,
            open_label: Some(OPEN_LABEL.to_string()),
            bulk: self.bulk,
        }))
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    const MEMBER: &str = "01HZZZZZZZZZZZZZZZZZZZMEMB";
    const OTHER: &str = "01HZZZZZZZZZZZZZZZZZZZ0THR";
    const TOPIC: &str = "01HZZZZZZZZZZZZZZZZZZZT0PC";

    fn notice() -> Notice {
        Notice {
            post_id: Ulid::new().to_string(),
            owed_since: "2026-12-15T00:00:00Z".to_string(),
            topic_id: TOPIC.to_string(),
            subject: "Hello".to_string(),
            body: "Hi {{SENDER}} <b>".to_string(),
            sender_id: MEMBER.to_string(),
            recipient_id: OTHER.to_string(),
            bulk: false,
        }
    }

    fn mailbox(recipients: Vec<EmailRecipient>) -> EntityMailbox {
        EntityMailbox {
            name: "Bee Count".to_string(),
            path: "/projects/bee-count/messages".to_string(),
            recipients,
        }
    }

    fn field<'a>(email: &'a SendEmailRequest, name: &str) -> &'a str {
        let fields = email.additional_data.as_ref().unwrap();
        &fields.iter().find(|(field, _)| field == name).unwrap().1
    }

    #[test]
    fn a_users_notice_goes_to_their_account_and_leads_to_their_messages() {
        let email = notice().email("Ada", None).unwrap().unwrap();

        check!(email.recipients == [EmailRecipient::UserId(OTHER.parse().unwrap())]);
        check!(
            field(&email, "CONVERSATION_URL").ends_with(&format!("/dashboard/messages/{TOPIC}"))
        );
        check!(!email.subject.contains("{{RECIPIENT}}"));
        check!(!email.template_html.contains("{{RECIPIENT}}"));
    }

    #[test]
    fn a_projects_notice_goes_to_its_recipients_and_leads_to_its_box() {
        let team = EmailRecipient::Email("team@example.org".to_string());
        let email = notice()
            .email("Ada", Some(mailbox(vec![team.clone()])))
            .unwrap()
            .unwrap();

        check!(email.recipients == [team]);
        check!(field(&email, "RECIPIENT") == "Bee Count");
        check!(
            field(&email, "CONVERSATION_URL")
                .ends_with(&format!("/projects/bee-count/messages/{TOPIC}"))
        );
    }

    #[test]
    fn a_project_with_nobody_to_tell_gets_no_email() {
        check!(
            notice()
                .email("Ada", Some(mailbox(Vec::new())))
                .unwrap()
                .is_none()
        );
    }

    /// The emailer escapes merge values, and merges them in one pass.
    #[test]
    fn what_people_wrote_is_only_ever_a_merge_value() {
        let email = notice().email("Ada", None).unwrap().unwrap();

        check!(!email.template_html.contains("<b>"));
        check!(email.template_html.contains("{{BODY}}"));
        check!(field(&email, "BODY") == "Hi {{SENDER}} <b>");
    }

    #[test]
    fn a_notice_is_given_up_on_after_two_days() {
        let at = |time: &str| time.parse::<Timestamp>().unwrap();

        check!(!notice().is_stale(at("2026-12-16T23:00:00Z")));
        check!(notice().is_stale(at("2026-12-17T01:00:00Z")));
    }

    /// A conversation opened in `OTHER`'s inbox, with two messages whose
    /// notices are owed.
    async fn owing() -> (SqlitePool, [String; 2]) {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        sqlx::query(
            r#"INSERT INTO "forums" ("forum_id", "slug", "name", "created_at")
               VALUES (?1, 'inbox-' || ?1, 'Inbox', '2026-12-15T00:00:00Z')"#,
        )
        .bind(OTHER)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            r#"INSERT INTO "topics" ("topic_id", "forum_id", "title", "content", "author_id", "created_at")
               VALUES (?, ?, 'Hello', 'Hi', ?, '2026-12-15T00:00:00Z')"#,
        )
        .bind(TOPIC)
        .bind(OTHER)
        .bind(MEMBER)
        .execute(&pool)
        .await
        .unwrap();

        let posts =
            ["01HZZZZZZZZZZZZZZZZZZZP0S1", "01HZZZZZZZZZZZZZZZZZZZP0S2"].map(str::to_string);
        for (post_id, batch) in posts.iter().zip([None, Some("batch")]) {
            let mut tx = Immediate::begin_with_retry(&pool, None, None)
                .await
                .unwrap();
            sqlx::query(
                r#"INSERT INTO "posts" ("post_id", "topic_id", "content", "author_id", "created_at", "approved", "batch")
                   VALUES (?, ?, 'Hi', ?, '2026-12-15T00:00:00Z', 1, ?)"#,
            )
            .bind(post_id)
            .bind(TOPIC)
            .bind(MEMBER)
            .bind(batch)
            .execute(&mut tx)
            .await
            .unwrap();
            owe(&mut tx, post_id).await.unwrap();
            tx.commit().await.unwrap();
        }

        (pool, posts)
    }

    #[tokio::test]
    async fn what_is_owed_is_read_in_order_and_goes_once_settled() {
        let (pool, [first, second]) = owing().await;

        let notices = owed(&pool, "").await.unwrap();
        check!(notices.len() == 2);
        check!(notices[0].post_id == first);
        check!(notices[0].recipient_id == OTHER);
        check!(!notices[0].bulk);
        check!(notices[1].bulk);

        check!(owed(&pool, &first).await.unwrap()[0].post_id == second);

        settle(&pool, &first).await.unwrap();
        check!(owed(&pool, "").await.unwrap().len() == 1);
    }

    #[tokio::test]
    async fn a_message_refused_or_deleted_since_is_owed_no_notice() {
        let (pool, [first, second]) = owing().await;

        sqlx::query(r#"UPDATE "posts" SET "is_deleted" = 1 WHERE "post_id" = ?"#)
            .bind(&first)
            .execute(&pool)
            .await
            .unwrap();
        forget_undelivered(&pool).await.unwrap();
        check!(owed(&pool, "").await.unwrap().len() == 1);

        sqlx::query(r#"DELETE FROM "posts" WHERE "post_id" = ?"#)
            .bind(&second)
            .execute(&pool)
            .await
            .unwrap();
        let left: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "delivery_notices""#)
            .fetch_one(&pool)
            .await
            .unwrap();
        check!(left == 0);
    }
}
