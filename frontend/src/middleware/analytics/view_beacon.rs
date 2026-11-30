//! Views put off until a page is shown.
//!
//! A browser loading a page speculatively -- a prefetch, a prerender -- has
//! not shown it to anybody, so that request is not counted. But the person
//! may well look at what it loaded, and then the browser shows the page
//! without asking again. So a page answering a prefetch carries a view
//! beacon: a signed note of the page it is, which `static/js/pagelife.js`
//! posts to `/-pageview` if and when the page is shown.
//!
//! The signature means a beacon can only count a view of a page this site
//! served for a prefetch, at the address it served it for. Orrery's view
//! beacon is signed the same way, for the same reason.

use hmac::{Hmac, Mac};
use lol_html::html_content::ContentType;
use lol_html::{RewriteStrSettings, element, rewrite_str};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The secret beacons are signed with. A key is derived from it for
/// beacons alone (see [`ViewBeacon::mac`]), so a beacon signature is
/// nothing that the secret's other uses would accept, nor the reverse.
const SECRET: &str = env!("SCISTARTER_JWT_SECRET");

/// Keeps what is signed for a beacon from passing for anything else.
const SALT: &str = "hydra.middleware.analytics.ViewBeacon";

/// The name of the `<meta>` element that carries a page's beacon.
const META_NAME: &str = "view-beacon";

/// A view of the page at `path` and `query`, put off until the page is shown.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ViewBeacon {
    /// The page's path.
    pub path: String,
    /// The page's query string, without its `?`; empty when there is none.
    pub query: String,
    /// Hex HMAC-SHA256 over the path and query.
    pub signature: String,
}

impl ViewBeacon {
    pub fn new(path: &str, query: &str) -> Self {
        ViewBeacon {
            path: path.to_owned(),
            query: query.to_owned(),
            signature: hex::encode(Self::mac(SECRET, path, query).finalize().into_bytes()),
        }
    }

    /// The MAC of a beacon, in the form of Django's `salted_hmac`, as
    /// orrery's beacon is: keyed with a hash of the salt and the secret.
    fn mac(secret: &str, path: &str, query: &str) -> Hmac<Sha256> {
        let key = Sha256::digest(format!("{SALT}{secret}").as_bytes());
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&key).expect("HMAC accepts a key of any length");

        // Neither a path nor a query string can hold a newline, so the pair
        // reads back only one way.
        mac.update(format!("{path}\n{query}").as_bytes());
        mac
    }

    /// Whether this site signed the beacon, compared in constant time.
    pub fn is_genuine(&self) -> bool {
        self.is_signed_with(SECRET)
    }

    fn is_signed_with(&self, secret: &str) -> bool {
        hex::decode(&self.signature).is_ok_and(|signature| {
            Self::mac(secret, &self.path, &self.query)
                .verify_slice(&signature)
                .is_ok()
        })
    }

    /// The element that carries the beacon in the page.
    fn meta(&self) -> String {
        let escape = |value: &str| {
            let mut escaped = String::new();
            sailfish::runtime::escape::escape_to_string(value, &mut escaped);
            escaped
        };

        format!(
            r#"<meta name="{META_NAME}" content="{}" data-path="{}" data-query="{}">"#,
            escape(&self.signature),
            escape(&self.path),
            escape(&self.query),
        )
    }

    /// `page` with the beacon in its `<head>`, or `None` for a page that has
    /// none to put it in.
    pub fn place_in(&self, page: &str) -> anyhow::Result<Option<String>> {
        let meta = self.meta();
        let mut placed = false;

        let rewritten = rewrite_str(
            page,
            RewriteStrSettings::new().append_element_content_handler(element!("head", |el| {
                if !placed {
                    el.append(&meta, ContentType::Html);
                    placed = true;
                }
                Ok(())
            })),
        )?;

        Ok(placed.then_some(rewritten))
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::ViewBeacon;

    #[test]
    fn a_beacon_this_site_signed_is_genuine() {
        check!(ViewBeacon::new("/projects/example", "lang=es").is_genuine());
    }

    #[test]
    fn a_beacon_for_another_page_is_not() {
        let mut beacon = ViewBeacon::new("/projects/example", "");
        beacon.path = String::from("/projects/another");

        check!(!beacon.is_genuine());
    }

    #[test]
    fn a_beacon_moved_between_path_and_query_is_not() {
        let mut beacon = ViewBeacon::new("/a", "b");
        beacon.path = String::from("/a\nb");
        beacon.query = String::new();

        check!(!beacon.is_genuine());
    }

    #[test]
    fn a_beacon_signed_with_another_secret_is_not() {
        let beacon = ViewBeacon::new("/projects/example", "");

        check!(!beacon.is_signed_with("some other secret"));
    }

    #[test]
    fn a_signature_that_is_not_hex_is_refused() {
        let mut beacon = ViewBeacon::new("/projects/example", "");
        beacon.signature = String::from("not hex at all");

        check!(!beacon.is_genuine());
    }

    #[test]
    fn the_beacon_goes_in_the_head() {
        let beacon = ViewBeacon::new("/projects/example", "a=1&b=\"2\"");
        let page = "<!doctype html><html><head><title>Example</title></head><body></body></html>";

        let placed = beacon.place_in(page).unwrap().unwrap();

        check!(placed.contains(r#"<meta name="view-beacon" content=""#));
        check!(placed.contains(r#"data-path="/projects/example""#));
        check!(placed.contains(r#"data-query="a=1&amp;b=&quot;2&quot;""#));
        check!(placed.find("<meta").unwrap() < placed.find("</head>").unwrap());
        check!(placed.find("<title>").unwrap() < placed.find("<meta").unwrap());
    }

    #[test]
    fn a_page_with_no_head_gets_no_beacon() {
        let beacon = ViewBeacon::new("/fragment", "");

        check!(beacon.place_in("<div>a fragment</div>").unwrap() == None);
    }
}
