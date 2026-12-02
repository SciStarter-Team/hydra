//! What SciStarter itself is to search engines and AI tools: the schema.org
//! `Organization` (<https://schema.org/Organization>) the home page and the
//! brand page carry.

use serde_json::{Value, json};

use crate::brand::MAIN;

/// SciStarter, as orrery's `brand::organization` describes it: the same
/// `@id`, so that both sites describe one organization.
fn organization() -> Value {
    json!({
        "@context": "https://schema.org",
        "@type": "Organization",
        "@id": "https://scistarter.org/#organization",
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
        "sameAs": [
            "https://www.facebook.com/SciStarter/",
            "https://twitter.com/SciStarter",
            "https://www.instagram.com/scistarter/",
            "https://www.youtube.com/channel/UCrsleLmnQlaPm5BoYHRiKrQ",
            "https://www.linkedin.com/company/scistarter/",
        ],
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
