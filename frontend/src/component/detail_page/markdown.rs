//! Writing a project's or an event's page as Markdown, for machines that
//! read text rather than HTML: what the two pages share, as orrery's
//! `detail::markdown` has it.

use super::link::{Link, To};
use crate::search::link::FinderLink;

/// What a page's address ends in to ask for it as Markdown. No slug has a
/// dot in it.
pub const SUFFIX: &str = ".md";

/// The page `slug` names, when `slug` asks for it as Markdown.
pub fn page_slug(slug: String) -> String {
    slug.strip_suffix(SUFFIX)
        .map(str::to_string)
        .unwrap_or(slug)
}

/// The address of the site the pages' own links are on.
pub fn site() -> String {
    format!("https://{}", super::DOMAIN)
}

/// Text set into a line of Markdown, to read as written: on one line, and
/// with what Markdown would take for markup escaped.
pub fn inline(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for (i, word) in text.split_whitespace().enumerate() {
        if i > 0 {
            escaped.push(' ');
        }
        for c in word.chars() {
            if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
    }
    escaped
}

/// An address as a link's destination: inside angle brackets, which allow
/// anything but the brackets themselves and line breaks, so those are
/// percent-encoded.
pub fn destination(url: &str) -> String {
    let mut written = String::from("<");
    for c in url.trim().chars() {
        match c {
            '<' => written.push_str("%3C"),
            '>' => written.push_str("%3E"),
            '\n' | '\r' => {}
            c => written.push(c),
        }
    }
    written.push('>');
    written
}

/// A link, reading `text`, to the page at `href` on the site.
pub fn site_link(text: &str, href: &str) -> String {
    format!(
        "[{}]({})",
        inline(text),
        destination(&format!("{}{href}", site()))
    )
}

/// One of a row's links, as Markdown: its text alone when it goes nowhere.
pub fn link(link: &Link) -> String {
    match &link.to {
        None => inline(&link.text),
        Some(To::Site(href)) => site_link(&link.text, href),
        Some(To::Elsewhere(href) | To::Visit(href) | To::Download(href)) => {
            format!("[{}]({})", inline(&link.text), destination(href))
        }
    }
}

/// Choices, each linked to the finder, in a sentence's list.
pub fn finder_links(links: &[FinderLink]) -> String {
    links
        .iter()
        .map(|link| site_link(&link.name, &link.path))
        .collect::<Vec<_>>()
        .join(", ")
}

/// An address, as a link to itself.
pub fn autolink(url: &str) -> String {
    format!("[{}]({})", inline(url.trim()), destination(url))
}

/// Whether a request accepting `accept` asks for Markdown rather than HTML:
/// when it names `text/markdown` itself, wanted (q > 0) no less than
/// `text/html`. A wildcard never asks for it, so a browser always gets the
/// page.
pub fn prefers_markdown(accept: &str) -> bool {
    let quality = |wanted: &str| -> Option<f32> {
        accept.split(',').find_map(|range| {
            let mut parts = range.split(';').map(str::trim);
            let media = parts.next()?;
            if !media.eq_ignore_ascii_case(wanted) {
                return None;
            }
            let q = parts
                .find_map(|param| param.strip_prefix("q="))
                .and_then(|q| q.trim().parse::<f32>().ok())
                .unwrap_or(1.0);
            Some(q)
        })
    };

    match quality("text/markdown") {
        Some(markdown) if markdown > 0.0 => {
            quality("text/html").is_none_or(|html| markdown >= html)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn text_is_set_into_markdown_as_written() {
        check!(inline("A *bold*\n claim") == "A \\*bold\\* claim");
        check!(destination("https://example.org/a b>") == "<https://example.org/a b%3E>");
        check!(autolink("https://x.org") == "[https://x.org](<https://x.org>)");
    }

    #[test]
    fn markdown_is_served_only_when_asked_for_by_name() {
        check!(prefers_markdown("text/markdown"));
        check!(prefers_markdown("text/markdown, text/html;q=0.9"));
        check!(prefers_markdown("text/html, text/markdown"));
        check!(!prefers_markdown("text/html, text/markdown;q=0.5"));
        check!(!prefers_markdown("text/markdown;q=0"));
        check!(!prefers_markdown("*/*"));
        check!(!prefers_markdown("text/*"));
        check!(!prefers_markdown(
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"
        ));
    }
}
