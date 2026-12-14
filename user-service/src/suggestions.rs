//! Edits members suggest to a page they can't edit themselves, kept for
//! staff to read and mark handled (`user.suggestions.*`), as orrery keeps
//! its `frontend.Suggestion`. The table's migrations describe what's kept.
//!
//! Until cutover, orrery's suggestions are copied here too ([`mirror`]),
//! and listed with those made here. Orrery keeps them meanwhile
//! ([`CopyKeeper`]): staff mark one handled there, and a change made to the
//! copy here is refused, since the next change orrery sends would undo it.

pub mod mirror;

use anyhow::{Error, anyhow};
use async_nats::service::Request;
use common::{
    message::suggestion::{
        Suggestion, SuggestionCreate, SuggestionList, SuggestionOrigin, SuggestionUpdate,
        SuggestionUpdated,
    },
    primary::CopyKeeper,
    service::decode_structured_message,
    shared::db,
    timestring::TimeString,
    ulid::AsUlid,
};
use sqlx::SqlitePool;
use ulid::Ulid;

/// The longest a suggestion's fields are kept, in characters.
const LONGEST_FIELD: usize = 500;

/// The longest a suggestion's text is kept, in characters.
const LONGEST_TEXT: usize = 10_000;

/// `user.suggestions.create`: keeps a member's suggestion; its id.
pub async fn create(req: &Request) -> Result<Ulid, Error> {
    let suggestion: SuggestionCreate = decode_structured_message(req.message.clone())?;
    store(db(), &suggestion, &TimeString::now()).await
}

/// `user.suggestions.list`: suggestions, newest first.
pub async fn list(req: &Request) -> Result<Vec<Suggestion>, Error> {
    let request: SuggestionList = decode_structured_message(req.message.clone())?;
    listed(db(), &request).await
}

/// `user.suggestions.update`: marks a suggestion handled or not, with
/// staff's notes, unless it's a copy orrery keeps; it, as it is now.
pub async fn update(req: &Request) -> Result<SuggestionUpdated, Error> {
    let request: SuggestionUpdate = decode_structured_message(req.message.clone())?;
    updated(db(), &request, CopyKeeper::now()).await
}

/// `text`, trimmed and no longer than `longest` characters.
fn kept(text: &str, longest: usize) -> String {
    text.trim().chars().take(longest).collect()
}

async fn store(
    pool: &SqlitePool,
    suggestion: &SuggestionCreate,
    when: &TimeString,
) -> Result<Ulid, Error> {
    let suggestion_id = Ulid::new();
    let id = suggestion_id.to_string();
    let user_id = suggestion.user_id.to_string();
    let kind = suggestion.kind.as_ref();
    let about = suggestion.about.to_string();
    let name = kept(&suggestion.name, LONGEST_FIELD);
    let email = kept(&suggestion.email, LONGEST_FIELD);
    let title = kept(&suggestion.title, LONGEST_FIELD);
    let text = kept(&suggestion.text, LONGEST_TEXT);
    sqlx::query!(
        r#"INSERT INTO "suggestions"
             ("suggestion_id", "user_id", "when", "kind", "about", "name", "email", "title", "text")
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"#,
        id,
        user_id,
        when,
        kind,
        about,
        name,
        email,
        title,
        text,
    )
    .execute(pool)
    .await?;
    Ok(suggestion_id)
}

/// A suggestion as it's stored.
struct Row {
    suggestion_id: String,
    user_id: Option<String>,
    orrery_id: Option<i64>,
    when: String,
    kind: String,
    about: String,
    name: String,
    email: String,
    title: String,
    text: String,
    handled: bool,
    staff_notes: String,
}

impl TryFrom<Row> for Suggestion {
    type Error = Error;

    fn try_from(row: Row) -> Result<Suggestion, Error> {
        let origin = match (row.user_id, row.orrery_id) {
            (Some(user_id), None) => SuggestionOrigin::Hydra {
                user_id: user_id.as_ulid()?,
                kind: row
                    .kind
                    .parse()
                    .map_err(|_| anyhow!("Unknown suggestion kind {:?}", row.kind))?,
                about: row.about.as_ulid()?,
            },
            (None, Some(orrery_id)) => SuggestionOrigin::Orrery {
                orrery_id: i32::try_from(orrery_id)?,
                kind: row.kind,
                about: row.about,
            },
            _ => {
                return Err(anyhow!(
                    "Suggestion {} is neither made here nor copied",
                    row.suggestion_id
                ));
            }
        };
        Ok(Suggestion {
            suggestion_id: row.suggestion_id.as_ulid()?,
            when: TimeString::try_from(row.when)?,
            origin,
            name: row.name,
            email: row.email,
            title: row.title,
            text: row.text,
            handled: row.handled,
            staff_notes: row.staff_notes,
        })
    }
}

async fn listed(pool: &SqlitePool, request: &SuggestionList) -> Result<Vec<Suggestion>, Error> {
    let include_handled = request.include_handled;
    let limit = i64::from(request.limit);
    sqlx::query_as!(
        Row,
        r#"SELECT "suggestion_id", "user_id", "orrery_id", "when", "kind", "about", "name",
                  "email", "title", "text", "handled" AS "handled: bool", "staff_notes"
           FROM "suggestions"
           WHERE ? OR NOT "handled"
           ORDER BY "when" DESC, "suggestion_id" DESC
           LIMIT ?"#,
        include_handled,
        limit,
    )
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(Suggestion::try_from)
    .collect()
}

/// The suggestion `id`.
async fn load(pool: &SqlitePool, id: Ulid) -> Result<Suggestion, Error> {
    let id = id.to_string();
    let row = sqlx::query_as!(
        Row,
        r#"SELECT "suggestion_id", "user_id", "orrery_id", "when", "kind", "about", "name",
                  "email", "title", "text", "handled" AS "handled: bool", "staff_notes"
           FROM "suggestions"
           WHERE "suggestion_id" = ?"#,
        id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| anyhow!("No suggestion {id}"))?;
    Suggestion::try_from(row)
}

async fn updated(
    pool: &SqlitePool,
    request: &SuggestionUpdate,
    keeper: CopyKeeper,
) -> Result<SuggestionUpdated, Error> {
    let kept = load(pool, request.suggestion_id).await?;
    if keeper.orrery_owns(kept.origin.orrery_id().map(i64::from)) {
        return Ok(SuggestionUpdated::KeptByOrrery(kept));
    }

    let id = request.suggestion_id.to_string();
    let notes = request.staff_notes.trim();
    let row = sqlx::query_as!(
        Row,
        r#"UPDATE "suggestions" SET "handled" = ?, "staff_notes" = ?
           WHERE "suggestion_id" = ?
           RETURNING "suggestion_id", "user_id", "orrery_id", "when", "kind", "about", "name",
                     "email", "title", "text", "handled" AS "handled: bool", "staff_notes""#,
        request.handled,
        notes,
        id,
    )
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| anyhow!("No suggestion {id}"))?;
    Ok(SuggestionUpdated::Updated(Suggestion::try_from(row)?))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use common::message::suggestion::SuggestionKind;

    use super::*;

    /// The suggestions table as its migrations make it, beside the
    /// accounts it refers to and the misc table the sync's cursor is kept
    /// in.
    pub(super) async fn pool() -> SqlitePool {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(":memory:")
            .foreign_keys(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::raw_sql(
            r#"CREATE TABLE "users" ("user_id" TEXT PRIMARY KEY NOT NULL);
               CREATE TABLE "misc" ("key" TEXT PRIMARY KEY NOT NULL, "value");
               INSERT INTO "users" VALUES ('01JN83CEPG945JDYRZAJT1BQRA');"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        for migration in [
            include_str!("../migrations/20261210123213_suggestions.up.sql"),
            include_str!("../migrations/20261210145619_suggestions_from_orrery.up.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&pool).await.unwrap();
        }
        pool
    }

    fn suggestion(text: &str) -> SuggestionCreate {
        SuggestionCreate {
            user_id: "01JN83CEPG945JDYRZAJT1BQRA".parse().unwrap(),
            kind: SuggestionKind::Project,
            about: "01JN83CEPG945JDYRZAJT1BQRW".parse().unwrap(),
            name: " Ada Lovelace ".into(),
            email: "ada@example.org".into(),
            title: "Suggest an Edit".into(),
            text: text.into(),
        }
    }

    #[tokio::test]
    async fn a_suggestion_waits_until_staff_mark_it_handled() {
        let pool = pool().await;
        let at = |when: &str| TimeString::try_from(when.to_string()).unwrap();
        let first = store(
            &pool,
            &suggestion("Fix the URL"),
            &at("2026-12-01T00:00:00Z"),
        )
        .await
        .unwrap();
        store(
            &pool,
            &suggestion("Add a photo"),
            &at("2026-12-02T00:00:00Z"),
        )
        .await
        .unwrap();

        let open = SuggestionList {
            include_handled: false,
            limit: 10,
        };
        let listed_open = listed(&pool, &open).await.unwrap();
        check!(listed_open.len() == 2);
        check!(listed_open[0].text == "Add a photo");
        check!(listed_open[1].name == "Ada Lovelace");
        check!(
            listed_open[1].origin
                == SuggestionOrigin::Hydra {
                    user_id: "01JN83CEPG945JDYRZAJT1BQRA".parse().unwrap(),
                    kind: SuggestionKind::Project,
                    about: "01JN83CEPG945JDYRZAJT1BQRW".parse().unwrap(),
                }
        );

        let SuggestionUpdated::Updated(handled) = updated(
            &pool,
            &SuggestionUpdate {
                suggestion_id: first,
                handled: true,
                staff_notes: "Fixed it.".into(),
            },
            CopyKeeper::Orrery,
        )
        .await
        .unwrap() else {
            panic!("a suggestion made here is staff's to mark");
        };
        check!(handled.handled);
        check!(handled.staff_notes == "Fixed it.");

        let listed_open = listed(&pool, &open).await.unwrap();
        check!(listed_open.len() == 1);
        check!(listed_open[0].text == "Add a photo");

        let all = listed(
            &pool,
            &SuggestionList {
                include_handled: true,
                limit: 10,
            },
        )
        .await
        .unwrap();
        check!(all.len() == 2);
    }

    #[tokio::test]
    async fn a_suggestion_goes_with_its_maker_and_a_copy_has_none() {
        let pool = pool().await;
        let at = TimeString::try_from("2026-12-01T00:00:00Z".to_string()).unwrap();
        store(&pool, &suggestion("Fix the URL"), &at).await.unwrap();
        sqlx::raw_sql(
            r#"INSERT INTO "suggestions" ("suggestion_id", "orrery_id", "when", "kind", "about", "text")
               VALUES ('01JN83CEPG945JDYRZAJT1BQRS', 7, '2026-12-02T00:00:00Z', 'web form',
                       'people-finder', 'What happens to these emails?')"#,
        )
        .execute(&pool)
        .await
        .unwrap();

        // Made here by an account, or copied from orrery: never both, nor
        // neither.
        for (user, orrery) in [(Some("01JN83CEPG945JDYRZAJT1BQRA"), Some(8)), (None, None)] {
            let both_or_neither = sqlx::query(
                r#"INSERT INTO "suggestions" ("suggestion_id", "user_id", "orrery_id", "when", "kind", "about", "text")
                   VALUES ('01JN83CEPG945JDYRZAJT1BQRT', ?, ?, '2026-12-03T00:00:00Z',
                           'project', 'x', 'y')"#,
            )
            .bind(user)
            .bind(orrery)
            .execute(&pool)
            .await;
            check!(both_or_neither.is_err());
        }

        sqlx::raw_sql(r#"DELETE FROM "users""#)
            .execute(&pool)
            .await
            .unwrap();
        let left = listed(
            &pool,
            &SuggestionList {
                include_handled: true,
                limit: 10,
            },
        )
        .await
        .unwrap();
        check!(left.len() == 1);
        check!(
            left[0].origin
                == SuggestionOrigin::Orrery {
                    orrery_id: 7,
                    kind: "web form".into(),
                    about: "people-finder".into(),
                }
        );
    }
}
