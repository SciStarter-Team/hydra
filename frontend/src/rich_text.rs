//! A stored rich-text field (a project's or an event's description, its
//! "how to join"), as HTML that is safe to show to everyone.
//!
//! Such a field holds Quill Delta JSON, or the HTML or Markdown it was
//! written in before the editor kept Deltas; [`common::quill::content_to_html`]
//! rebuilds any of them as HTML from the Delta, so only what the editor can
//! express survives. Whatever it can't read is shown as the text it is, never
//! as the HTML it might be: the forms and the API store what they're sent, so
//! a value that merely looks like a Delta (it starts with `{`) and isn't one
//! would otherwise reach the page as written.

use crate::component::html_escape;

/// `content` as HTML, and the Delta it was read as when it wasn't one
/// already.
pub fn rendered(content: &str) -> (String, Option<String>) {
    common::quill::content_to_html(content).unwrap_or_else(|_| (as_text(content), None))
}

/// `content` as HTML; see [`rendered`].
pub fn html(content: &str) -> String {
    rendered(content).0
}

/// `content` as plain text: a paragraph per run of lines.
fn as_text(content: &str) -> String {
    content
        .split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| format!("<p>{}</p>", html_escape(paragraph).replace('\n', "<br>")))
        .collect()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn what_looks_like_a_delta_but_isnt_is_shown_as_text() {
        let html = html(r#"{<img src=x onerror="alert(1)">"#);
        check!(!html.contains("<img"));
        check!(html.starts_with("<p>{&lt;img"));
    }

    #[test]
    fn a_delta_is_rendered() {
        check!(html(r#"{"ops":[{"insert":"Hi\n"}]}"#).contains("Hi"));
    }

    #[test]
    fn html_is_rebuilt_without_its_active_parts() {
        let html =
            html(r#"<p>Hi <a href="javascript:alert(1)">there</a></p><script>alert(2)</script>"#);
        check!(!html.contains("javascript:"));
        check!(!html.contains("<script"));
    }

    #[test]
    fn text_keeps_its_paragraphs() {
        check!(as_text("a\nb\n\nc <d>") == "<p>a<br>b</p><p>c &lt;d&gt;</p>");
    }
}
