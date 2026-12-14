//! What SciStarter itself is to search engines and AI tools: the schema.org
//! `Organization` (<https://schema.org/Organization>) the home page and the
//! brand page carry.

use serde_json::{Value, json};

use crate::{brand::MAIN, share::Handles};

/// SciStarter's own accounts, which the footer links to (by /go links) and
/// shared posts mention.
pub const FACEBOOK: &str = "https://www.facebook.com/SciStarter/";
pub const X: &str = "https://twitter.com/SciStarter";
pub const INSTAGRAM: &str = "https://www.instagram.com/scistarter/";
pub const YOUTUBE: &str = "https://www.youtube.com/channel/UCrsleLmnQlaPm5BoYHRiKrQ";
pub const LINKEDIN: &str = "https://www.linkedin.com/company/scistarter/";

/// SciStarter's accounts, as the share widget mentions them.
pub fn handles() -> Handles {
    Handles::of(X, INSTAGRAM, FACEBOOK, LINKEDIN)
}

/// The `@id` SciStarter is known by, on this site and orrery's.
pub const ID: &str = "https://scistarter.org/#organization";

/// SciStarter, as orrery's `brand::organization` describes it: the same
/// `@id`, so that both sites describe one organization.
pub fn organization() -> Value {
    json!({
        "@context": "https://schema.org",
        "@type": "Organization",
        "@id": ID,
        "name": "SciStarter",
        "slogan": "Science we can do together.",
        "url": "https://scistarter.org/",
        "logo": {
            "@type": "ImageObject",
            "url": format!("https://static.scistarter.org/backport/img/logo/png/{}.png", MAIN.file),
            "width": MAIN.width,
            "height": MAIN.height,
            "caption": "SciStarter",
        },
        "sameAs": [FACEBOOK, X, INSTAGRAM, YOUTUBE, LINKEDIN],
    })
}

/// SciStarter as JSON-LD, safe inside a `<script>`.
pub fn json_ld() -> String {
    crate::component::detail_page::json_ld(&organization())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn scistarter_is_the_organization_orrery_describes() {
        let described: Value = serde_json::from_str(&json_ld()).unwrap();
        check!(described["@type"] == "Organization");
        check!(described["@id"] == "https://scistarter.org/#organization");
        check!(described["logo"]["width"] == 1500);
        check!(described["logo"]["height"] == 535);
    }
}
