//! For the middleware that rewrite the pages they pass on.

use lol_html::html_content::ContentType;
use lol_html::{RewriteStrSettings, element, rewrite_str};
use poem::Response;

/// The body of `response` if it is an HTML page, taken out of the response
/// so that a middleware can rewrite it; it is put back, changed or not, with
/// `set_body`. A response that is not a page keeps its body, and gives
/// `None`.
pub async fn take_html_body(response: &mut Response) -> poem::Result<Option<String>> {
    let is_html = response
        .content_type()
        .is_some_and(|content_type| content_type.starts_with("text/html"));

    if !is_html {
        return Ok(None);
    }

    Ok(Some(response.take_body().into_string().await?))
}

/// `page` with `markup` at the end of its `<head>`, or `None` for a page
/// that has none to put it in, such as a fragment for htmx to swap in.
pub fn append_to_head(page: &str, markup: &str) -> anyhow::Result<Option<String>> {
    let mut placed = false;

    let rewritten = rewrite_str(
        page,
        RewriteStrSettings::new().append_element_content_handler(element!("head", |el| {
            if !placed {
                el.append(markup, ContentType::Html);
                placed = true;
            }
            Ok(())
        })),
    )?;

    Ok(placed.then_some(rewritten))
}

/// `value` escaped to stand in an attribute's value or in text.
pub fn escape(value: &str) -> String {
    let mut escaped = String::new();
    sailfish::runtime::escape::escape_to_string(value, &mut escaped);
    escaped
}
