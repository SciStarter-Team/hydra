// OAuth2 / OIDC types and database structures

use crate::peering::LoadStorePeered;
use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use serde::{Deserialize, Serialize};

/// A fresh random 256-bit secret, encoded as URL-safe base64: the form of
/// every code, token and client secret the provider issues.
pub fn random_token() -> String {
    use base64::engine::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use rand::Rng;

    let mut rng = rand::thread_rng();
    let bytes: Vec<u8> = (0..32).map(|_| rng.r#gen::<u8>()).collect();
    URL_SAFE_NO_PAD.encode(&bytes)
}

/// How a client proves who it is at the token endpoint.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::AsRefStr, strum::EnumString,
)]
pub enum ClientAuth {
    /// Its secret, in the request body.
    #[strum(serialize = "client_secret_post")]
    SecretPost,
    /// Its secret, as HTTP Basic credentials.
    #[strum(serialize = "client_secret_basic")]
    SecretBasic,
    /// Nothing: a public client (an assistant's app, which cannot keep a
    /// secret) proves itself with PKCE alone.
    #[strum(serialize = "none")]
    Public,
}

/// How a client came to be known.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, strum::AsRefStr, strum::EnumString,
)]
#[strum(serialize_all = "snake_case")]
pub enum ClientRegistration {
    /// Made by staff in the admin.
    Admin,
    /// Registered itself (RFC 7591).
    Registered,
    /// Its `client_id` is the URL of a Client ID Metadata Document, which is
    /// fetched when it is used.
    MetadataDocument,
}

/// OAuth2 Client
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Client {
    pub client_id: String,
    /// Empty for a public client.
    pub client_secret: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub created: TimeString,
    pub owner_user_id: Option<String>,
    pub auth: ClientAuth,
    pub registration: ClientRegistration,
    /// Its home page, as it described itself.
    pub client_uri: Option<String>,
    /// When its metadata document was last fetched, for a
    /// [`ClientRegistration::MetadataDocument`] client.
    pub fetched: Option<TimeString>,
}

impl Client {
    /// Whether it is a public client, which has no secret.
    pub fn is_public(&self) -> bool {
        self.auth == ClientAuth::Public
    }

    /// Verify redirect URI is allowed for this client
    pub fn verify_redirect_uri(&self, uri: &str) -> bool {
        self.redirect_uris
            .iter()
            .any(|allowed| super::redirect::RedirectPolicy::matches(allowed, uri))
    }

    /// Verify scope is allowed for this client
    pub fn verify_scope(&self, scope: &str) -> bool {
        let requested_scopes: Vec<&str> = scope.split_whitespace().collect();
        requested_scopes
            .iter()
            .all(|s| self.allowed_scopes.contains(&s.to_string()))
    }

    /// Verify client secret using a constant-time comparison to avoid leaking
    /// the secret through timing side channels.
    pub fn verify_secret(&self, secret: &str) -> bool {
        use subtle::ConstantTimeEq;

        // A public client has no secret, and nothing presented matches one.
        if self.client_secret.is_empty() {
            return false;
        }

        self.client_secret
            .as_bytes()
            .ct_eq(secret.as_bytes())
            .into()
    }
}

impl LoadStorePeered for Client {
    type DatabaseKey = String; // client_id
    const GROUP: &str = "oauth2_client";
    const SPECIFIC: &str = "client_id";

    async fn save_to_database(&self) -> Result<(), Error> {
        let redirect_uris = self.redirect_uris.join("\n");
        let allowed_scopes = self.allowed_scopes.join(" ");
        let created_str = self.created.to_string();
        let auth = self.auth.as_ref();
        let registration = self.registration.as_ref();
        let fetched = self.fetched.as_ref().map(|fetched| fetched.to_string());

        // An upsert: REPLACE would delete the row first, and the delete
        // cascades to every token and authorization code issued to the client.
        sqlx::query!(
            "INSERT INTO oauth2_clients
             (client_id, client_secret, client_name, redirect_uris, allowed_scopes, created,
              owner_user_id, token_endpoint_auth_method, registration, client_uri, fetched)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (client_id) DO UPDATE SET
               client_secret = excluded.client_secret,
               client_name = excluded.client_name,
               redirect_uris = excluded.redirect_uris,
               allowed_scopes = excluded.allowed_scopes,
               created = excluded.created,
               owner_user_id = excluded.owner_user_id,
               token_endpoint_auth_method = excluded.token_endpoint_auth_method,
               registration = excluded.registration,
               client_uri = excluded.client_uri,
               fetched = excluded.fetched",
            self.client_id,
            self.client_secret,
            self.client_name,
            redirect_uris,
            allowed_scopes,
            created_str,
            self.owner_user_id,
            auth,
            registration,
            self.client_uri,
            fetched,
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn read_from_database(client_id: Self::DatabaseKey) -> Result<Self, Error> {
        let row = sqlx::query!(
            "SELECT client_id, client_secret, client_name, redirect_uris, allowed_scopes, created,
                    owner_user_id, token_endpoint_auth_method, registration, client_uri, fetched
             FROM oauth2_clients WHERE client_id = ?",
            client_id
        )
        .fetch_one(db())
        .await?;

        Ok(Client {
            auth: row.token_endpoint_auth_method.parse()?,
            registration: row.registration.parse()?,
            client_uri: row.client_uri,
            fetched: row.fetched.map(TimeString::try_from).transpose()?,
            client_id: row.client_id,
            client_secret: row.client_secret,
            client_name: row.client_name,
            redirect_uris: row.redirect_uris.lines().map(|s| s.to_string()).collect(),
            allowed_scopes: row
                .allowed_scopes
                .split_whitespace()
                .map(|s| s.to_string())
                .collect(),
            created: row.created.try_into()?,
            owner_user_id: row.owner_user_id,
        })
    }

    async fn delete_from_database(client_id: Self::DatabaseKey) -> Result<(), Error> {
        sqlx::query!("DELETE FROM oauth2_clients WHERE client_id = ?", client_id)
            .execute(db())
            .await?;
        Ok(())
    }
}

/// Authorization Code
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizationCode {
    pub code: String,
    pub client_id: String,
    pub user_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub expires_at: TimeString,
    pub code_challenge: Option<String>,
    pub code_challenge_method: Option<String>,
    pub created: TimeString,
    /// The URL of the resource the grant is for (RFC 8707).
    pub resource: Option<String>,
}

impl AuthorizationCode {
    /// Create a new authorization code
    pub fn new(
        client_id: String,
        user_id: String,
        redirect_uri: String,
        scope: String,
        code_challenge: Option<String>,
        code_challenge_method: Option<String>,
        resource: Option<String>,
    ) -> Self {
        let code = random_token();

        let created = TimeString::now();
        let expires_at = {
            use jiff::{Timestamp, ToSpan};
            let ts: Timestamp = created.clone().try_into().unwrap();
            let expires_ts = ts.checked_add(10.minutes()).unwrap();
            TimeString::from(expires_ts)
        };

        Self {
            code,
            client_id,
            user_id,
            redirect_uri,
            scope,
            expires_at,
            code_challenge,
            code_challenge_method,
            created,
            resource,
        }
    }

    /// Check if code has expired
    pub fn is_expired(&self) -> bool {
        use jiff::Timestamp;
        let now: Timestamp = TimeString::now().try_into().unwrap();
        let expires: Timestamp = self.expires_at.clone().try_into().unwrap();
        now > expires
    }
}

impl LoadStorePeered for AuthorizationCode {
    type DatabaseKey = String; // code
    const GROUP: &str = "oauth2_authz";
    const SPECIFIC: &str = "code";

    async fn save_to_database(&self) -> Result<(), Error> {
        let expires_str = self.expires_at.to_string();
        let created_str = self.created.to_string();

        sqlx::query!(
            "INSERT OR REPLACE INTO oauth2_authorization_codes
             (code, client_id, user_id, redirect_uri, scope, expires_at, code_challenge, code_challenge_method, created, resource)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            self.code,
            self.client_id,
            self.user_id,
            self.redirect_uri,
            self.scope,
            expires_str,
            self.code_challenge,
            self.code_challenge_method,
            created_str,
            self.resource,
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn read_from_database(code: Self::DatabaseKey) -> Result<Self, Error> {
        let row = sqlx::query!(
            "SELECT code, client_id, user_id, redirect_uri, scope, expires_at, code_challenge, code_challenge_method, created, resource
             FROM oauth2_authorization_codes WHERE code = ?",
            code
        )
        .fetch_one(db())
        .await?;

        Ok(Self {
            code: row.code,
            client_id: row.client_id,
            user_id: row.user_id,
            redirect_uri: row.redirect_uri,
            scope: row.scope,
            expires_at: row.expires_at.try_into()?,
            code_challenge: row.code_challenge,
            code_challenge_method: row.code_challenge_method,
            created: row.created.try_into()?,
            resource: row.resource,
        })
    }

    async fn delete_from_database(code: Self::DatabaseKey) -> Result<(), Error> {
        sqlx::query!(
            "DELETE FROM oauth2_authorization_codes WHERE code = ?",
            code
        )
        .execute(db())
        .await?;
        Ok(())
    }
}

/// Access Token
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessToken {
    pub token: String,
    pub client_id: String,
    pub user_id: String,
    pub scope: String,
    pub expires_at: TimeString,
    pub created: TimeString,
    /// The URL of the resource it may be used at (RFC 8707); `None` for the
    /// provider's own endpoints.
    pub resource: Option<String>,
}

impl AccessToken {
    /// Create a new access token
    pub fn new(
        client_id: String,
        user_id: String,
        scope: String,
        resource: Option<String>,
    ) -> Self {
        let token = random_token();

        let created = TimeString::now();
        let expires_at = {
            use jiff::{Timestamp, ToSpan};
            let ts: Timestamp = created.clone().try_into().unwrap();
            let expires_ts = ts.checked_add(1.hour()).unwrap();
            TimeString::from(expires_ts)
        };

        Self {
            token,
            client_id,
            user_id,
            scope,
            expires_at,
            created,
            resource,
        }
    }

    /// Check if token has expired
    pub fn is_expired(&self) -> bool {
        use jiff::Timestamp;
        let now: Timestamp = TimeString::now().try_into().unwrap();
        let expires: Timestamp = self.expires_at.clone().try_into().unwrap();
        now > expires
    }
}

impl LoadStorePeered for AccessToken {
    type DatabaseKey = String; // token
    const GROUP: &str = "oauth2_token";
    const SPECIFIC: &str = "token";

    async fn save_to_database(&self) -> Result<(), Error> {
        let expires_str = self.expires_at.to_string();
        let created_str = self.created.to_string();

        sqlx::query!(
            "INSERT OR REPLACE INTO oauth2_access_tokens (token, client_id, user_id, scope, expires_at, created, resource)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            self.token,
            self.client_id,
            self.user_id,
            self.scope,
            expires_str,
            created_str,
            self.resource,
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn read_from_database(token: Self::DatabaseKey) -> Result<Self, Error> {
        let row = sqlx::query!(
            "SELECT token, client_id, user_id, scope, expires_at, created, resource
             FROM oauth2_access_tokens WHERE token = ?",
            token
        )
        .fetch_one(db())
        .await?;

        Ok(Self {
            token: row.token,
            client_id: row.client_id,
            user_id: row.user_id,
            scope: row.scope,
            expires_at: row.expires_at.try_into()?,
            created: row.created.try_into()?,
            resource: row.resource,
        })
    }

    async fn delete_from_database(token: Self::DatabaseKey) -> Result<(), Error> {
        sqlx::query!("DELETE FROM oauth2_access_tokens WHERE token = ?", token)
            .execute(db())
            .await?;
        Ok(())
    }
}

/// Refresh Token
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshToken {
    pub token: String,
    pub access_token: String,
    pub client_id: String,
    pub user_id: String,
    pub scope: String,
    pub expires_at: TimeString,
    pub created: TimeString,
    /// The resource the access tokens it brings may be used at.
    pub resource: Option<String>,
}

impl RefreshToken {
    /// Create a new refresh token, for the same grant as `access_token`.
    pub fn new(access_token: &AccessToken) -> Self {
        let token = random_token();

        let created = TimeString::now();
        let expires_at = {
            use jiff::{Timestamp, ToSpan};
            let ts: Timestamp = created.clone().try_into().unwrap();
            let expires_ts = ts.checked_add(30.days()).unwrap();
            TimeString::from(expires_ts)
        };

        Self {
            token,
            access_token: access_token.token.clone(),
            client_id: access_token.client_id.clone(),
            user_id: access_token.user_id.clone(),
            scope: access_token.scope.clone(),
            expires_at,
            created,
            resource: access_token.resource.clone(),
        }
    }

    /// Check if token has expired
    pub fn is_expired(&self) -> bool {
        use jiff::Timestamp;
        let now: Timestamp = TimeString::now().try_into().unwrap();
        let expires: Timestamp = self.expires_at.clone().try_into().unwrap();
        now > expires
    }
}

impl LoadStorePeered for RefreshToken {
    type DatabaseKey = String; // token
    const GROUP: &str = "oauth2_refresh";
    const SPECIFIC: &str = "token";

    async fn save_to_database(&self) -> Result<(), Error> {
        let expires_str = self.expires_at.to_string();
        let created_str = self.created.to_string();

        sqlx::query!(
            "INSERT OR REPLACE INTO oauth2_refresh_tokens (token, access_token, client_id, user_id, scope, expires_at, created, resource)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            self.token,
            self.access_token,
            self.client_id,
            self.user_id,
            self.scope,
            expires_str,
            created_str,
            self.resource,
        )
        .execute(db())
        .await?;

        Ok(())
    }

    async fn read_from_database(token: Self::DatabaseKey) -> Result<Self, Error> {
        let row = sqlx::query!(
            "SELECT token, access_token, client_id, user_id, scope, expires_at, created, resource
             FROM oauth2_refresh_tokens WHERE token = ?",
            token
        )
        .fetch_one(db())
        .await?;

        Ok(Self {
            token: row.token,
            access_token: row.access_token,
            client_id: row.client_id,
            user_id: row.user_id,
            scope: row.scope,
            expires_at: row.expires_at.try_into()?,
            created: row.created.try_into()?,
            resource: row.resource,
        })
    }

    async fn delete_from_database(token: Self::DatabaseKey) -> Result<(), Error> {
        sqlx::query!("DELETE FROM oauth2_refresh_tokens WHERE token = ?", token)
            .execute(db())
            .await?;
        Ok(())
    }
}
