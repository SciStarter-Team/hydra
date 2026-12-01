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
//!
//! The web and email addresses written bare in its text are links, as the
//! Vue pages' `ss-markdown` linked them and orrery's pages do
//! (`render_markdown`): those with a scheme, and email addresses, outside
//! links and code. A field the Vue pages showed with `no-linkify`, a
//! project's materials, keeps them as text ([`Addresses::AsText`]).
//!
//! Its links open in a new tab, as the page's own links out do
//! ([`LinkTarget::NewTab`]).

use common::quill::{
    ContentFormat, Delta, Insert, LinkTarget, Op, delta_to_html_with, detect_format, to_delta,
};
use serde_json::Value;

use crate::component::html_escape;

mod markdown;

pub use markdown::{escape as escape_markdown, markdown};

/// What becomes of the web and email addresses written bare in a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Addresses {
    Linked,
    AsText,
}

/// `content` as HTML, its bare addresses links, and the Delta it was read
/// as when it wasn't one already (without those links, which are only how
/// it's shown).
pub fn rendered(content: &str) -> (String, Option<String>) {
    rendered_with(content, Addresses::Linked)
}

/// `content` as HTML, with its bare addresses as `addresses` says, and the
/// Delta it was read as when it wasn't one already.
pub fn rendered_with(content: &str, addresses: Addresses) -> (String, Option<String>) {
    render(content, addresses).unwrap_or_else(|_| (as_text(content), None))
}

/// `content` as HTML; see [`rendered`].
pub fn html(content: &str) -> String {
    rendered(content).0
}

/// `content` as HTML, with its bare addresses as `addresses` says.
pub fn html_with(content: &str, addresses: Addresses) -> String {
    rendered_with(content, addresses).0
}

fn render(content: &str, addresses: Addresses) -> Result<(String, Option<String>), anyhow::Error> {
    let format = detect_format(content);
    if format == ContentFormat::Empty {
        return Ok((String::new(), None));
    }

    let delta_json = to_delta(content, format)?;
    let mut delta: Delta = serde_json::from_str(&delta_json)?;
    if addresses == Addresses::Linked {
        link_bare_addresses(&mut delta);
    }
    let html = delta_to_html_with(&serde_json::to_string(&delta)?, LinkTarget::NewTab)?;

    let read_as = (format != ContentFormat::Delta).then_some(delta_json);
    Ok((html, read_as))
}

/// Make links of the addresses in `delta`'s text that aren't in a link or
/// code already: inline code, or a line of a code block, whose format is
/// on the newline ending it.
fn link_bare_addresses(delta: &mut Delta) {
    let attribute = |op: &Op, name: &str| {
        op.attributes
            .as_ref()
            .is_some_and(|attributes| attributes.contains_key(name))
    };

    // Whether each line is code, by its ending's format.
    let mut code_lines = Vec::new();
    for op in &delta.ops {
        if let Some(Insert::Text(text)) = &op.insert {
            let code = attribute(op, "code-block");
            code_lines.extend(text.matches('\n').map(|_| code));
        }
    }

    let finder = linkify::LinkFinder::new();
    let mut line = 0;
    let mut ops = Vec::with_capacity(delta.ops.len());
    for op in std::mem::take(&mut delta.ops) {
        let Some(Insert::Text(text)) = &op.insert else {
            ops.push(op);
            continue;
        };
        if attribute(&op, "link") || attribute(&op, "code") {
            line += text.matches('\n').count();
            ops.push(op);
            continue;
        }

        // The op's text, a piece per line, each line's addresses split out
        // as links with the op's own format.
        let mut pieces: Vec<(String, Option<String>)> = Vec::new();
        for segment in text.split_inclusive('\n') {
            let (words, ending) = match segment.strip_suffix('\n') {
                Some(words) => (words, "\n"),
                None => (segment, ""),
            };
            let code = code_lines.get(line).copied().unwrap_or(false);
            if code {
                pieces.push((words.to_owned(), None));
            } else {
                for span in finder.spans(words) {
                    pieces.push((span.as_str().to_owned(), address_link(&span)));
                }
            }
            if !ending.is_empty() {
                pieces.push((ending.to_owned(), None));
                line += 1;
            }
        }

        if pieces.iter().all(|(_, link)| link.is_none()) {
            ops.push(op);
            continue;
        }
        // Text runs between links stay one op each, as they were written.
        let mut run = String::new();
        for (words, link) in pieces {
            match link {
                None => run.push_str(&words),
                Some(link) => {
                    if !run.is_empty() {
                        ops.push(Op {
                            insert: Some(Insert::Text(std::mem::take(&mut run))),
                            attributes: op.attributes.clone(),
                        });
                    }
                    let mut attributes = op.attributes.clone().unwrap_or_default();
                    attributes.insert("link".to_owned(), Value::String(link));
                    ops.push(Op {
                        insert: Some(Insert::Text(words)),
                        attributes: Some(attributes),
                    });
                }
            }
        }
        if !run.is_empty() {
            ops.push(Op {
                insert: Some(Insert::Text(run)),
                attributes: op.attributes.clone(),
            });
        }
    }
    delta.ops = ops;
}

/// Plain text, such as a review, as HTML: escaped, its bare addresses links
/// as a rich-text field's are. Its line breaks are the page's to keep
/// (`white-space: pre-line`).
pub fn text_html(text: &str) -> String {
    linkify::LinkFinder::new()
        .spans(text)
        .map(|span| {
            let words = html_escape(span.as_str());
            match address_link(&span) {
                Some(link) => format!(r#"<a href="{}">{words}</a>"#, html_escape(&link)),
                None => words,
            }
        })
        .collect()
}

/// Where an address found in text links to: a web address as written, an
/// email address by `mailto:`. Only the web's own schemes are links; any
/// other, which could be a script's, stays text.
fn address_link(span: &linkify::Span) -> Option<String> {
    let words = span.as_str();
    match span.kind()? {
        linkify::LinkKind::Email => Some(format!("mailto:{words}")),
        _ => {
            let (scheme, _) = words.split_once(':')?;
            ["http", "https"]
                .iter()
                .any(|web| scheme.eq_ignore_ascii_case(web))
                .then(|| words.to_owned())
        }
    }
}

/// `content` as plain text, without its formatting: what a search result or
/// a link preview says of it. Content that can't be read as rich text is its
/// own text already.
pub fn plain_text(content: &str) -> String {
    match common::quill::content_to_html(content) {
        Ok((_, Some(delta))) => common::quill::delta_to_excerpt(&delta, usize::MAX),
        Ok((_, None)) => common::quill::delta_to_excerpt(content, usize::MAX),
        Err(_) => content.to_string(),
    }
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

/// A stored rich-text field as the form's text box shows it, to edit: text
/// as it was written, and rich text (a Quill Delta, or HTML) as the
/// Markdown it says ([`markdown`]), which the page renders
/// as it renders the rest.
pub fn editable(stored: &str) -> String {
    match detect_format(stored) {
        ContentFormat::Delta | ContentFormat::Html => markdown(stored),
        ContentFormat::Markdown | ContentFormat::Empty => stored.to_string(),
    }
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
    fn bare_addresses_are_links() {
        let html = html(
            r#"{"ops":[{"insert":"Register at https://www.eventbrite.com/e/123 or write to birds@example.org.\n"}]}"#,
        );
        check!(html.contains(
            r#"<a href="https://www.eventbrite.com/e/123" target="_blank" rel="noopener noreferrer">https://www.eventbrite.com/e/123</a>"#
        ));
        check!(html.contains(
            r#"<a href="mailto:birds@example.org" target="_blank" rel="noopener noreferrer">birds@example.org</a>."#
        ));
        check!(html.starts_with("<p>Register at "));
    }

    /// A link written in the field leads out of the page, so it opens in a
    /// new tab, as the page's own links out do.
    #[test]
    fn written_links_open_in_a_new_tab() {
        let html = html(
            r#"{"ops":[{"insert":"the form","attributes":{"link":"https://example.org/form"}},{"insert":"\n"}]}"#,
        );
        check!(
            html == r#"<p><a href="https://example.org/form" target="_blank" rel="noopener noreferrer">the form</a></p>"#
        );
    }

    #[test]
    fn an_address_keeps_the_format_of_its_words() {
        let html = html(
            r#"{"ops":[{"insert":"see https://example.org","attributes":{"bold":true}},{"insert":"\n"}]}"#,
        );
        check!(html.contains("https://example.org"));
        check!(html.matches("<strong>").count() == 2);
        check!(html.contains(r#"href="https://example.org""#));
    }

    #[test]
    fn addresses_without_a_scheme_stay_text() {
        let html = html(r#"{"ops":[{"insert":"Visit example.org today\n"}]}"#);
        check!(!html.contains("<a "));
    }

    #[test]
    fn links_and_code_are_left_as_written() {
        let linked = html(
            r#"{"ops":[{"insert":"the site","attributes":{"link":"https://example.org/a"}},{"insert":" https://example.org/b","attributes":{"link":"https://example.org/c"}},{"insert":"\n"}]}"#,
        );
        check!(!linked.contains(r#"href="https://example.org/b""#));

        let code = html(
            r#"{"ops":[{"insert":"https://example.org/x","attributes":{"code":true}},{"insert":"\ncurl https://example.org/y"},{"insert":"\n","attributes":{"code-block":true}},{"insert":"then https://example.org/z\n"}]}"#,
        );
        check!(!code.contains(r#"href="https://example.org/x""#));
        check!(!code.contains(r#"href="https://example.org/y""#));
        check!(code.contains(r#"href="https://example.org/z""#));
    }

    #[test]
    fn markdown_and_html_are_linked_too_but_read_without_the_links() {
        let (html, read_as) = rendered("Tickets: https://example.org/t");
        check!(html.contains(r#"href="https://example.org/t""#));
        check!(!read_as.unwrap().contains("link"));
    }

    #[test]
    fn plain_text_is_escaped_and_its_addresses_linked() {
        let html = text_html("Great <b>fun</b>!\nPhotos: https://example.org/p?a=1&b=2");
        check!(html.starts_with("Great &lt;b&gt;fun&lt;/b&gt;!\nPhotos: "));
        check!(html.ends_with(
            r#"<a href="https://example.org/p?a=1&amp;b=2">https://example.org/p?a=1&amp;b=2</a>"#
        ));
    }

    #[test]
    fn only_the_webs_schemes_are_links() {
        check!(!text_html("javascript://%0aalert(1)").contains("<a "));
        check!(!html(r#"{"ops":[{"insert":"javascript://%0aalert(1)\n"}]}"#).contains("<a "));
    }

    #[test]
    fn a_field_kept_as_text_links_nothing() {
        let html = html_with(
            r#"{"ops":[{"insert":"Buy at https://example.org\n"}]}"#,
            Addresses::AsText,
        );
        check!(!html.contains("<a "));
    }

    #[test]
    fn text_keeps_its_paragraphs() {
        check!(as_text("a\nb\n\nc <d>") == "<p>a<br>b</p><p>c &lt;d&gt;</p>");
    }
}
