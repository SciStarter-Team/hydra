//! Pictures that a page links to on another site, served from ours.
//!
//! A picture shown straight from another company's servers tells that
//! company who looked at the page. So a picture link that isn't one of ours
//! is shown through the thumbnail service, at an address under [`PREFIX`]
//! that carries the link and a tag only the site can make: the service
//! fetches what the site itself chose to show, and nothing a stranger names,
//! so it can't be used as anyone's proxy.
//!
//! The frontend [`Signer::path`]s the links it shows, and the thumbnail
//! service [`Signer::verify`]s them, both keyed by the same secret, so the
//! address format is defined here once.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use url::Url;

/// Where the thumbnail service serves picture links.
pub const PREFIX: &str = "/-link";

/// What a signing key is derived for, so that the key made from a secret
/// that has another use never matches anything made for that use.
const PURPOSE: &[u8] = b"picture-link v1";

type Tag = Hmac<Sha256>;

/// Makes and checks picture-link addresses.
#[derive(Clone)]
pub struct Signer {
    key: [u8; 32],
}

impl Signer {
    /// The signer keyed by `secret`, which the frontend and the thumbnail
    /// service share.
    pub fn new(secret: &[u8]) -> Self {
        let mut derive = Tag::new_from_slice(secret).expect("HMAC takes any key length");
        derive.update(PURPOSE);
        Signer {
            key: derive.finalize().into_bytes().into(),
        }
    }

    fn tag(&self, link: &str) -> Tag {
        let mut tag = Tag::new_from_slice(&self.key).expect("HMAC takes any key length");
        tag.update(link.as_bytes());
        tag
    }

    /// The thumbnail service's path for `link`: `/-link/<tag>/<link>`, each
    /// part base64url.
    pub fn path(&self, link: &Url) -> String {
        let tag = self.tag(link.as_str()).finalize().into_bytes();
        format!(
            "{PREFIX}/{}/{}",
            URL_SAFE_NO_PAD.encode(tag),
            URL_SAFE_NO_PAD.encode(link.as_str())
        )
    }

    /// The link that `tag` and `encoded`, a [`Signer::path`]'s two parts,
    /// stand for, if this signer made them.
    pub fn verify(&self, tag: &str, encoded: &str) -> Option<Url> {
        let tag = URL_SAFE_NO_PAD.decode(tag).ok()?;
        let link = String::from_utf8(URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
        self.tag(&link).verify_slice(&tag).ok()?;
        Url::parse(&link).ok()
    }
}

/// `image` as a link to a picture on the web, if it is one: an absolute
/// `http` or `https` URL.
pub fn web_link(image: &str) -> Option<Url> {
    let url = Url::parse(image.trim()).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn link() -> Url {
        Url::parse("https://example.org/pictures/owl.jpg?size=large").unwrap()
    }

    fn parts(path: &str) -> (&str, &str) {
        let rest = path
            .strip_prefix(PREFIX)
            .unwrap()
            .strip_prefix('/')
            .unwrap();
        rest.split_once('/').unwrap()
    }

    #[test]
    fn a_path_verifies_as_its_link() {
        let signer = Signer::new(b"secret");
        let path = signer.path(&link());
        let (tag, encoded) = parts(&path);

        check!(signer.verify(tag, encoded) == Some(link()));
        check!(
            path.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/-_".contains(&b))
        );
    }

    #[test]
    fn another_secrets_path_is_refused() {
        let path = Signer::new(b"other").path(&link());
        let (tag, encoded) = parts(&path);

        check!(Signer::new(b"secret").verify(tag, encoded) == None);
    }

    #[test]
    fn a_changed_link_is_refused() {
        let signer = Signer::new(b"secret");
        let path = signer.path(&link());
        let (tag, _) = parts(&path);
        let elsewhere = URL_SAFE_NO_PAD.encode("https://example.org/pictures/cat.jpg");

        check!(signer.verify(tag, &elsewhere) == None);
        check!(signer.verify("not-a-tag!", &elsewhere) == None);
    }

    #[test]
    fn only_web_addresses_are_links() {
        check!(web_link(" https://example.org/a.png ").is_some());
        check!(web_link("http://example.org/a").is_some());
        check!(web_link("ftp://example.org/a.png").is_none());
        check!(web_link("/-uploaded/01ABC").is_none());
        check!(web_link("").is_none());
    }
}
