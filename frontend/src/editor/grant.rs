//! Who is a content editor: someone staff have named as one, who may then
//! connect an AI assistant to edit the site's pages and may keep pictures in
//! the editors' image library.
//!
//! Being staff is not enough. An editor's assistant can publish to the
//! public site, so the right is given person by person.

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use ulid::Ulid;

use crate::peering::LoadStorePeered;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ContentEditor {
    pub user_id: Ulid,
    /// The staff member who made them an editor.
    pub granted_by: Ulid,
    pub granted: TimeString,
}

impl ContentEditor {
    pub fn new(user_id: Ulid, granted_by: Ulid) -> ContentEditor {
        ContentEditor {
            user_id,
            granted_by,
            granted: TimeString::now(),
        }
    }

    /// Whether `user_id` is a content editor.
    pub async fn is_editor(user_id: Ulid) -> Result<bool, Error> {
        let user_id = user_id.to_string();

        Ok(sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM "content_editors" WHERE "user_id" = ?) AS "is: bool""#,
            user_id
        )
        .fetch_one(db())
        .await?)
    }

    /// Every editor, the most recently named first.
    pub async fn all() -> Result<Vec<ContentEditor>, Error> {
        sqlx::query!(
            r#"SELECT "user_id", "granted_by", "granted" FROM "content_editors"
               ORDER BY "granted" DESC"#
        )
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| {
            Ok(ContentEditor {
                user_id: row.user_id.parse()?,
                granted_by: row.granted_by.parse()?,
                granted: row.granted.try_into()?,
            })
        })
        .collect()
    }
}

impl LoadStorePeered for ContentEditor {
    type DatabaseKey = Ulid;

    const GROUP: &str = "content_editor";

    async fn save_to_database(&self) -> Result<(), Error> {
        let user_id = self.user_id.to_string();
        let granted_by = self.granted_by.to_string();
        let granted = self.granted.to_string();

        sqlx::query!(
            r#"INSERT INTO "content_editors" ("user_id", "granted_by", "granted")
               VALUES (?, ?, ?)
               ON CONFLICT ("user_id") DO UPDATE SET
                 "granted_by" = excluded."granted_by",
                 "granted" = excluded."granted""#,
            user_id,
            granted_by,
            granted,
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn read_from_database(user_id: Self::DatabaseKey) -> Result<Self, Error> {
        let key = user_id.to_string();

        let row = sqlx::query!(
            r#"SELECT "granted_by", "granted" FROM "content_editors" WHERE "user_id" = ?"#,
            key
        )
        .fetch_one(db())
        .await?;

        Ok(ContentEditor {
            user_id,
            granted_by: row.granted_by.parse()?,
            granted: row.granted.try_into()?,
        })
    }

    async fn delete_from_database(user_id: Self::DatabaseKey) -> Result<(), Error> {
        let user_id = user_id.to_string();

        sqlx::query!(
            r#"DELETE FROM "content_editors" WHERE "user_id" = ?"#,
            user_id
        )
        .execute(db())
        .await?;

        Ok(())
    }
}
