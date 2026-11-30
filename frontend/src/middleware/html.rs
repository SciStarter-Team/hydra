//! For the middleware that rewrite the pages they pass on.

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
