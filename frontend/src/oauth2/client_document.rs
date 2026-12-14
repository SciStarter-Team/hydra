//! Clients known by a Client ID Metadata Document: a client whose
//! `client_id` is an HTTPS URL, at which it publishes a JSON description of
//! itself. Nothing is registered ahead of time; the document is fetched when
//! the client is first used, and again once it is a day old.

use std::time::Duration;

use anyhow::{Error, anyhow, bail};
use common::timestring::TimeString;
use serde::Deserialize;
use url::Url;

use super::redirect::RedirectPolicy;
use super::scope;
use super::types::{Client, ClientAuth, ClientRegistration};
use crate::peering::LoadStorePeered;

/// How long a fetched document is trusted before it is fetched again.
const FRESH_FOR: jiff::SignedDuration = jiff::SignedDuration::from_hours(24);

/// How long the client's site has to answer.
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

/// The largest document accepted.
const MAX_DOCUMENT_BYTES: usize = 64 * 1024;

/// Whether `client_id` names a metadata document rather than a registered
/// client: an HTTPS URL with a path.
pub fn is_document_url(client_id: &str) -> bool {
    client_id.starts_with("https://") && check_url(client_id).is_ok()
}

/// The client `client_id` names: one whose id is the URL of its metadata
/// document, or one registered here.
pub async fn resolve(client_id: &str) -> Result<Client, Error> {
    if is_document_url(client_id) {
        client(client_id).await
    } else {
        Client::load(client_id.to_string()).await
    }
}

/// The client whose `client_id` is the URL of its metadata document,
/// fetching the document if it has not been, or not lately.
pub async fn client(client_id: &str) -> Result<Client, Error> {
    check_url(client_id)?;

    if let Ok(known) = Client::load(client_id.to_string()).await {
        if is_fresh(&known) {
            return Ok(known);
        }
    }

    let document = fetch(client_id).await?;
    let client = document.into_client(client_id)?;
    client.store().await?;

    Ok(client)
}

/// Whether a known client's document was fetched recently enough to trust.
fn is_fresh(client: &Client) -> bool {
    let Some(fetched) = &client.fetched else {
        return false;
    };
    let Ok(fetched) = jiff::Timestamp::try_from(fetched.clone()) else {
        return false;
    };

    jiff::Timestamp::now().duration_since(fetched) < FRESH_FOR
}

/// Refuse a URL that may not name a metadata document: it must be HTTPS,
/// carry a path, and have no fragment, credentials, or dot segments.
fn check_url(client_id: &str) -> Result<(), Error> {
    let url = Url::parse(client_id)?;

    if url.scheme() != "https" {
        bail!("a client metadata document must be served over HTTPS");
    }
    if url.path() == "/" || url.path().is_empty() {
        bail!("a client metadata document URL must have a path");
    }
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        bail!("a client metadata document URL may not have a fragment or credentials");
    }
    // `Url` normalizes dot segments away, so a URL that had any no longer
    // reads as it was written.
    if url.as_str() != client_id {
        bail!("a client metadata document URL must be written in its normal form");
    }

    Ok(())
}

/// The parts of a client metadata document this provider reads.
#[derive(Debug, Deserialize)]
struct Document {
    client_id: String,
    client_name: Option<String>,
    client_uri: Option<String>,
    redirect_uris: Vec<String>,
    #[serde(default)]
    token_endpoint_auth_method: Option<String>,
}

impl Document {
    /// The client it describes, if it describes one this provider serves.
    fn into_client(self, url: &str) -> Result<Client, Error> {
        if self.client_id != url {
            bail!("the client metadata document at {url} names a different client_id");
        }

        match self.token_endpoint_auth_method.as_deref() {
            None | Some("none") => {}
            Some(other) => bail!("client authentication by {other} is not supported"),
        }

        if self.redirect_uris.is_empty() {
            bail!("the client metadata document lists no redirect_uris");
        }
        for uri in &self.redirect_uris {
            RedirectPolicy::Native.check(uri)?;
        }

        let host = Url::parse(url)?
            .host_str()
            .ok_or_else(|| anyhow!("{url} has no host"))?
            .to_string();

        Ok(Client {
            client_id: self.client_id,
            client_secret: String::new(),
            client_name: self
                .client_name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(host),
            redirect_uris: self.redirect_uris,
            allowed_scopes: scope::for_public_clients(),
            created: TimeString::now(),
            owner_user_id: None,
            auth: ClientAuth::Public,
            registration: ClientRegistration::MetadataDocument,
            client_uri: self.client_uri,
            fetched: Some(TimeString::now()),
        })
    }
}

/// Fetch and parse the document at `url`: a public address only, no
/// redirects, a few seconds and a few tens of kilobytes at most.
async fn fetch(url: &str) -> Result<Document, Error> {
    let fetched = tokio::time::timeout(FETCH_TIMEOUT, async {
        let mut response = crate::ssrf::guarded_get_unredirected(url).await?;

        if !response.status().is_success() {
            bail!("{url} answered {}", response.status());
        }

        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            body.extend_from_slice(&chunk);
            if body.len() > MAX_DOCUMENT_BYTES {
                bail!("the client metadata document at {url} is too large");
            }
        }

        Ok(body)
    })
    .await
    .map_err(|_| anyhow!("{url} took too long to answer"))??;

    Ok(serde_json::from_slice(&fetched)?)
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;

    const URL: &str = "https://assistant.example/oauth/client.json";

    fn document(value: serde_json::Value) -> Document {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn document_urls_are_https_with_a_path_in_normal_form() {
        check!(is_document_url(URL));
        check!(!is_document_url("https://assistant.example/"));
        check!(!is_document_url("http://assistant.example/client.json"));
        check!(!is_document_url(
            "https://assistant.example/a/../client.json"
        ));
        check!(!is_document_url("my-client"));
    }

    #[test]
    fn a_document_describes_a_public_client_limited_to_resource_scopes() {
        let client = document(json!({
            "client_id": URL,
            "client_name": "An Assistant",
            "redirect_uris": ["https://assistant.example/callback"],
            "token_endpoint_auth_method": "none"
        }))
        .into_client(URL)
        .unwrap();

        check!(client.client_name == "An Assistant");
        check!(client.is_public());
        check!(client.registration == ClientRegistration::MetadataDocument);
        check!(client.allowed_scopes == vec!["pages".to_string()]);
    }

    #[test]
    fn a_document_for_another_client_is_refused() {
        let result = document(json!({
            "client_id": "https://elsewhere.example/client.json",
            "redirect_uris": ["https://assistant.example/callback"]
        }))
        .into_client(URL);

        check!(result.is_err());
    }

    #[test]
    fn a_nameless_client_is_called_by_its_host() {
        let client = document(json!({
            "client_id": URL,
            "redirect_uris": ["http://127.0.0.1/callback"]
        }))
        .into_client(URL)
        .unwrap();

        check!(client.client_name == "assistant.example");
    }
}
