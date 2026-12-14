//! Which redirect URIs a client may register.
//!
//! A web application staff register is reached over HTTPS. A client that
//! registers itself is usually an assistant's app: a web app, or a desktop
//! or command-line app on the person's own computer, which listens on a
//! loopback address or is opened through a scheme of its own (RFC 8252). It
//! has no secret, so the code it is sent is protected by PKCE rather than by
//! where it is sent.

use anyhow::{Error, bail};
use url::{Host, Url};

/// What kind of client a redirect URI is being registered for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectPolicy {
    /// A web application, registered by staff.
    Web,
    /// A public client that registered itself.
    Native,
}

/// Schemes a redirect must never use, whatever the client: each would run
/// or show something in the browser itself instead of returning to an app.
const FORBIDDEN_SCHEMES: &[&str] = &["javascript", "data", "file", "vbscript", "about", "blob"];

impl RedirectPolicy {
    /// Refuse `uri` unless a client of this kind may register it.
    pub fn check(&self, uri: &str) -> Result<(), Error> {
        let parsed = Url::parse(uri).map_err(|e| anyhow::anyhow!("Invalid URI '{uri}': {e}"))?;

        if parsed.fragment().is_some() {
            bail!("Redirect URIs cannot contain fragments: {uri}");
        }

        match parsed.scheme() {
            "https" => Ok(()),
            "http" if is_loopback(&parsed) => match self {
                RedirectPolicy::Native => Ok(()),
                RedirectPolicy::Web if cfg!(debug_assertions) => Ok(()),
                RedirectPolicy::Web => {
                    bail!("Only HTTPS redirect URIs are allowed in production: {uri}")
                }
            },
            "http" => bail!("A plain HTTP redirect URI must be a loopback address: {uri}"),
            scheme if FORBIDDEN_SCHEMES.contains(&scheme) => {
                bail!("Redirect URIs may not use the {scheme}: scheme")
            }
            _ => match self {
                RedirectPolicy::Native => Ok(()),
                RedirectPolicy::Web => bail!("Only HTTPS redirect URIs are allowed: {uri}"),
            },
        }
    }

    /// Whether `presented` is the registered `registered`. A loopback
    /// redirect matches whatever port it is presented with, since a native
    /// app takes whatever port is free when it runs (RFC 8252 §7.3); every
    /// other redirect must match exactly.
    pub fn matches(registered: &str, presented: &str) -> bool {
        if registered == presented {
            return true;
        }

        let (Ok(mut registered), Ok(mut presented)) =
            (Url::parse(registered), Url::parse(presented))
        else {
            return false;
        };

        if registered.scheme() != "http" || !is_loopback(&registered) || !is_loopback(&presented) {
            return false;
        }

        let _ = registered.set_port(None);
        let _ = presented.set_port(None);
        registered == presented
    }
}

/// Whether `url` is addressed to this computer.
fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn web_clients_return_over_https() {
        check!(
            RedirectPolicy::Web
                .check("https://app.example/callback")
                .is_ok()
        );
        check!(RedirectPolicy::Web.check("myapp://callback").is_err());
        check!(
            RedirectPolicy::Web
                .check("http://app.example/callback")
                .is_err()
        );
    }

    #[test]
    fn native_clients_may_use_loopback_and_their_own_schemes() {
        check!(
            RedirectPolicy::Native
                .check("https://claude.ai/api/mcp/auth_callback")
                .is_ok()
        );
        check!(
            RedirectPolicy::Native
                .check("http://127.0.0.1:33418/callback")
                .is_ok()
        );
        check!(
            RedirectPolicy::Native
                .check("http://localhost/callback")
                .is_ok()
        );
        check!(
            RedirectPolicy::Native
                .check("cursor://anysphere.cursor-mcp/oauth")
                .is_ok()
        );
        check!(
            RedirectPolicy::Native
                .check("http://app.example/callback")
                .is_err()
        );
    }

    #[test]
    fn no_client_may_redirect_into_the_browser_itself() {
        for uri in [
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///etc/passwd",
        ] {
            check!(RedirectPolicy::Native.check(uri).is_err());
            check!(RedirectPolicy::Web.check(uri).is_err());
        }
        check!(
            RedirectPolicy::Native
                .check("https://app.example/cb#x")
                .is_err()
        );
    }

    #[test]
    fn loopback_redirects_match_on_any_port_and_others_exactly() {
        check!(RedirectPolicy::matches(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51234/callback"
        ));
        check!(!RedirectPolicy::matches(
            "http://127.0.0.1/callback",
            "http://127.0.0.1:51234/elsewhere"
        ));
        check!(!RedirectPolicy::matches(
            "https://app.example/callback",
            "https://app.example:8443/callback"
        ));
        check!(RedirectPolicy::matches(
            "https://app.example/callback",
            "https://app.example/callback"
        ));
    }
}
