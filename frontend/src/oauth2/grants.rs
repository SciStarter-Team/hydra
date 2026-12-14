//! The apps someone has let act for them, and taking that back.
//!
//! What lets an app act for someone is the tokens it holds for them: its
//! unexpired access and refresh tokens, and any authorization code not yet
//! exchanged for them. Revoking deletes all of them, on every frontend, so
//! that the app has to ask again.

use anyhow::Error;
use common::timestring::TimeString;
use ulid::Ulid;

use super::{
    client_document,
    types::{AccessToken, AuthorizationCode, RefreshToken},
};
use crate::{db, peering::LoadStorePeered};

/// An app someone has connected, to one resource.
#[derive(Debug, Clone)]
pub struct Grant {
    pub client_id: String,
    pub client_name: String,
    /// Its home page, if it gave one.
    pub client_uri: Option<String>,
    /// When it was first given a token, of those it holds.
    pub since: TimeString,
    /// When it was last given one.
    pub latest: TimeString,
}

/// The apps `user_id` has connected to `resource` (a resource's URL, or
/// `None` for the provider's own endpoints), most recently connected first.
pub async fn of_user(user_id: Ulid, resource: Option<&str>) -> Result<Vec<Grant>, Error> {
    let user_id = user_id.to_string();
    let now = TimeString::now();

    let rows = sqlx::query!(
        r#"SELECT client_id AS "client_id!", MIN(created) AS "since!: String",
                  MAX(created) AS "latest!: String"
           FROM (
             SELECT client_id, created FROM oauth2_access_tokens
             WHERE user_id = ?1 AND expires_at > ?2 AND resource IS ?3
             UNION ALL
             SELECT client_id, created FROM oauth2_refresh_tokens
             WHERE user_id = ?1 AND expires_at > ?2 AND resource IS ?3
           )
           GROUP BY client_id
           ORDER BY MAX(created) DESC"#,
        user_id,
        now,
        resource,
    )
    .fetch_all(db())
    .await?;

    let mut grants = Vec::with_capacity(rows.len());
    for row in rows {
        let client = client_document::resolve(&row.client_id).await.ok();
        grants.push(Grant {
            client_name: client
                .as_ref()
                .map_or_else(|| "An app".to_string(), |client| client.client_name.clone()),
            client_uri: client.and_then(|client| client.client_uri),
            client_id: row.client_id,
            since: TimeString::try_from(row.since)?,
            latest: TimeString::try_from(row.latest)?,
        });
    }

    Ok(grants)
}

/// Take back what `user_id` let apps do at `resource`: only `client_id`'s,
/// if it is given, otherwise every app's. Gives how many tokens and codes
/// were deleted.
pub async fn revoke(
    user_id: Ulid,
    client_id: Option<&str>,
    resource: Option<&str>,
) -> Result<usize, Error> {
    let user_id = user_id.to_string();

    let access = sqlx::query_scalar!(
        r#"SELECT token FROM oauth2_access_tokens
           WHERE user_id = ?1 AND resource IS ?2 AND (?3 IS NULL OR client_id = ?3)"#,
        user_id,
        resource,
        client_id,
    )
    .fetch_all(db())
    .await?;
    let refresh = sqlx::query_scalar!(
        r#"SELECT token FROM oauth2_refresh_tokens
           WHERE user_id = ?1 AND resource IS ?2 AND (?3 IS NULL OR client_id = ?3)"#,
        user_id,
        resource,
        client_id,
    )
    .fetch_all(db())
    .await?;
    let codes = sqlx::query_scalar!(
        r#"SELECT code FROM oauth2_authorization_codes
           WHERE user_id = ?1 AND resource IS ?2 AND (?3 IS NULL OR client_id = ?3)"#,
        user_id,
        resource,
        client_id,
    )
    .fetch_all(db())
    .await?;

    let deleted = access.len() + refresh.len() + codes.len();
    for token in refresh {
        RefreshToken::delete(token).await?;
    }
    for token in access {
        AccessToken::delete(token).await?;
    }
    for code in codes {
        AuthorizationCode::delete(code).await?;
    }

    Ok(deleted)
}
