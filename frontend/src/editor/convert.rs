//! Pages made with the retired page builder, read without it.
//!
//! A page-builder page keeps, in its source, the HTML each placed component
//! rendered to, wrapped in the `{$ slot $}` markers that say where it was
//! placed. Showing the page is showing that HTML with the markers taken out,
//! which is what [`baked_html`] gives; it is what the page is shown as when
//! the builder is not built in, and what converting it to an editors' page
//! ([`super::edit::adopt`]) starts from.

use anyhow::{Error, anyhow, bail};
use common::shared::db;
use ulid::Ulid;

/// The page-builder page `page_id`: its name, and its source.
pub async fn page_builder_page(page_id: Ulid) -> Result<(String, String), Error> {
    let key = page_id.to_string();
    let row = sqlx::query!(
        r#"SELECT "name", "source" FROM "pagebuilder_pages" WHERE "page_id" = ?"#,
        key
    )
    .fetch_optional(db())
    .await?
    .ok_or_else(|| anyhow!("There is no page-builder page {page_id}."))?;

    Ok((row.name, row.source))
}

/// The HTML page-builder `source` shows: the source with its slot markers
/// taken out. Refuses source holding any other directive, which only the
/// builder could run.
///
/// Directives are found as the builder finds them: from each `{$` to the
/// next `$}`.
pub fn baked_html(source: &str) -> Result<String, Error> {
    let mut html = String::with_capacity(source.len());
    let mut rest = source;

    while let Some(open) = rest.find("{$") {
        html.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        let close = after
            .find("$}")
            .ok_or_else(|| anyhow!("A directive is left open: {}", excerpt(&rest[open..])))?;
        let directive = after[..close].trim();

        if !is_slot_marker(directive) {
            bail!(
                "The page uses the directive {{$ {} $}}, which only the page builder can show.",
                excerpt(directive)
            );
        }
        rest = &after[close + 2..];
    }
    html.push_str(rest);

    Ok(html)
}

/// Whether `directive` (what is between `{$` and `$}`) opens or closes a
/// slot.
fn is_slot_marker(directive: &str) -> bool {
    directive == "/slot"
        || directive == "slot"
        || directive
            .strip_prefix("slot")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

fn excerpt(text: &str) -> &str {
    let mut end = text.len().min(60);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn slot_markers_come_out_and_their_html_stays() {
        let source = "{$ slot header component=01KPNBC0J5B81RGAWCQJYQWNSM title=\"Contact Us\" $}\n\
                      <header><h1>Contact Us</h1>{$ slot intro $}{$ /slot $}</header>\n\
                      {$ /slot $}\n\
                      {$ slot body component=01KPNBC0M7C41F48FF32SXG9M2 body=\"<p>Hi</p>\" $}<p>Hi</p>{$ /slot $}";

        check!(
            baked_html(source).unwrap() == "\n<header><h1>Contact Us</h1></header>\n\n<p>Hi</p>"
        );
    }

    #[test]
    fn other_directives_are_refused() {
        check!(baked_html("<p>{$ widget name=finder $}</p>").is_err());
        check!(baked_html("<p>{$ tr \"Hello\" $}</p>").is_err());
        check!(baked_html("<p>{$= title $}</p>").is_err());
        check!(baked_html("<p>{$ slotted $}</p>").is_err());
        check!(baked_html("<p>{$ slot a ").is_err());
    }

    /// What a page is shown as without the builder is what the builder
    /// shows: here, the shape every page-builder page on the site has, a
    /// header component with an empty slot of its own, and nested slots.
    #[cfg(feature = "page-builder")]
    #[tokio::test]
    async fn the_builder_shows_the_same_html() {
        use crate::builder::context::{Context, ContextMode};
        use crate::builder::render::CompiledTemplate;
        use sqlx::SqlitePool;

        let source = "{$ slot header component=01KPNBC0J5B81RGAWCQJYQWNSM subtitle= title=\"Contact Us\" $}\n\n\n\
                      <header class=\"text-center mb-8\">\n  <h1 class=\"ss-large mb-2\">Contact Us</h1>\n  \n  \
                      {$ slot intro $}{$ /slot $}\n</header>\n{$ /slot $}\n\
                      {$ slot body component=01KVR86GED6D8DBX1G4E8EGHG9 count=2 $}\
                      {$ slot item_t_0 component=01KPNBC0M7C41F48FF32SXG9M2 body=\"<p>One</p>\" $}\n\n\
                      <div class=\"ss-text\">\n  <p>One</p>\n</div>\n{$ /slot $}\
                      {$ slot item_t_1 $}{$ /slot $}{$ /slot $}\n";

        let pool = Box::leak(Box::new(SqlitePool::connect(":memory:").await.unwrap()));
        let ctx = Context::new(pool, &None, ContextMode::Presenting).unwrap();
        let shown = CompiledTemplate::compile(source)
            .unwrap()
            .render(&ctx)
            .await
            .unwrap();

        check!(baked_html(source).unwrap() == shown);
    }

    #[test]
    fn html_without_directives_is_unchanged() {
        check!(baked_html("<p>a $ b { c }</p>").unwrap() == "<p>a $ b { c }</p>");
    }
}
