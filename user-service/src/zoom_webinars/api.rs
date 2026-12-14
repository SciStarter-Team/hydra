//! Zoom's REST API, as the import reads it: a token for the account's
//! Server-to-Server OAuth app, and GET requests that wait out Zoom's rate
//! limits and follow its pages. A port of orrery's `src/zoom/api.rs`.
//!
//! The app's credentials are `ZOOM_INFO_ACCOUNT_ID`, `ZOOM_INFO_CLIENT_ID`
//! and `ZOOM_INFO_CLIENT_SECRET`, built in as the service's other keys are.
//! The app needs these scopes: `user:read:list_users:admin`,
//! `webinar:read:list_webinars:admin`, `webinar:read:webinar:admin`,
//! `webinar:read:list_registrants:admin`,
//! `webinar:read:list_past_instances:admin` and
//! `report:read:list_webinar_participants:admin`.

use std::{sync::LazyLock, time::Duration};

use anyhow::{Error, anyhow};
use reqwest::StatusCode;
use serde_json::Value;

const API: &str = "https://api.zoom.us/v2";
const TOKEN: &str = "https://zoom.us/oauth/token";

/// The most Zoom lets a list page hold.
const PAGE_SIZE: &str = "300";

/// How many times a request is tried while Zoom answers that the app is
/// asking too often.
const ATTEMPTS: u32 = 5;

fn client() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .user_agent("SciStarter/1.0 (+https://scistarter.org)")
            .build()
            .expect("the Zoom client builds")
    });
    &CLIENT
}

/// Why Zoom didn't answer a request with what was asked for.
#[derive(Debug)]
pub(super) enum Failure {
    /// Zoom answered with a failing status, and said why.
    Refused {
        status: StatusCode,
        /// Zoom's own code for the refusal, from the body, or 0.
        code: i64,
        message: String,
    },
    /// The request failed before Zoom could answer it.
    Broken(Error),
}

impl From<reqwest::Error> for Failure {
    fn from(err: reqwest::Error) -> Failure {
        Failure::Broken(err.into())
    }
}

impl From<Failure> for Error {
    fn from(failure: Failure) -> Error {
        match failure {
            Failure::Refused {
                status,
                code,
                message,
            } => anyhow!("Zoom answered {status} ({code}): {message}"),
            Failure::Broken(err) => err,
        }
    }
}

/// A session with Zoom's API on behalf of the account.
pub(super) struct Zoom {
    token: String,
}

impl Zoom {
    /// A session, with a token for the account's app.
    pub(super) async fn connect() -> Result<Zoom, Error> {
        let response = client()
            .post(TOKEN)
            .query(&[
                ("grant_type", "account_credentials"),
                ("account_id", env!("ZOOM_INFO_ACCOUNT_ID")),
            ])
            .basic_auth(
                env!("ZOOM_INFO_CLIENT_ID"),
                Some(env!("ZOOM_INFO_CLIENT_SECRET")),
            )
            .send()
            .await?;

        let answer = answer(response).await?;
        let token = answer["access_token"]
            .as_str()
            .ok_or_else(|| anyhow!("Zoom gave no token for the account's app."))?
            .to_string();

        Ok(Zoom { token })
    }

    /// What Zoom answers a GET of `path` (below `/v2`) with `query`.
    pub(super) async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, Failure> {
        let mut attempt = 1;

        loop {
            let response = client()
                .get(format!("{API}{path}"))
                .query(query)
                .bearer_auth(&self.token)
                .send()
                .await?;

            if response.status() == StatusCode::TOO_MANY_REQUESTS && attempt < ATTEMPTS {
                let wait = response
                    .headers()
                    .get("retry-after")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(u64::from(attempt));
                eprintln!("zoom: {path} was refused for asking too often; trying again in {wait}s");
                tokio::time::sleep(Duration::from_secs(wait.min(60))).await;
                attempt += 1;
                continue;
            }

            return answer(response).await;
        }
    }

    /// Every item of the list under `key` in Zoom's answers to `path`,
    /// following its pages.
    pub(super) async fn list(
        &self,
        path: &str,
        query: &[(&str, &str)],
        key: &str,
    ) -> Result<Vec<Value>, Failure> {
        let mut items = Vec::new();
        let mut next = String::new();

        loop {
            let mut paged: Vec<(&str, &str)> = query.to_vec();
            paged.push(("page_size", PAGE_SIZE));
            if !next.is_empty() {
                paged.push(("next_page_token", &next));
            }

            let mut answer = self.get(path, &paged).await?;

            if let Value::Array(page) = answer[key].take() {
                items.extend(page);
            }

            match answer["next_page_token"].as_str() {
                Some(token) if !token.is_empty() => next = token.to_string(),
                _ => return Ok(items),
            }
        }
    }
}

/// The JSON a response carries, or Zoom's reason for refusing.
async fn answer(response: reqwest::Response) -> Result<Value, Failure> {
    let status = response.status();

    if status.is_success() {
        return Ok(response.json().await?);
    }

    let body: Value = response.json().await.unwrap_or_default();

    Err(Failure::Refused {
        status,
        code: body["code"].as_i64().unwrap_or_default(),
        message: body["message"]
            .as_str()
            .or_else(|| body["reason"].as_str())
            .unwrap_or_default()
            .to_string(),
    })
}

/// A path segment holding a meeting's UUID, which Zoom wants encoded twice
/// when it begins with `/` or holds `//`, and accepts encoded twice always.
pub(super) fn uuid_segment(uuid: &str) -> String {
    urlencoding::encode(&urlencoding::encode(uuid)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn a_uuid_is_encoded_twice() {
        check!(uuid_segment("abc/+d//e==") == "abc%252F%252Bd%252F%252Fe%253D%253D");
        check!(uuid_segment("plain") == "plain");
    }
}
