//! A stored rich-text field as Markdown, for the forms of a page written for
//! machines (an event's or a project's `.md`): orrery keeps its organizers'
//! text as Markdown and copies it out verbatim; hydra keeps a Quill Delta,
//! and writes what it holds as Markdown.
//!
//! Only what Markdown can say is kept: headings, paragraphs, lists, quotes,
//! code, emphasis, links and images. Underlining, colours, super- and
//! subscripts, and the editor's row and column layouts are left as their
//! text.

use std::collections::HashMap;

use common::quill::{ContentFormat, Delta, Insert, detect_format, to_delta};

/// `content`, a stored rich-text field, as Markdown; empty when there's
/// nothing to say. Content that can't be read as rich text is its own text,
/// escaped.
pub fn markdown(content: &str) -> String {
    let delta = match detect_format(content) {
        ContentFormat::Empty => return String::new(),
        _ => to_delta(content, None)
            .ok()
            .and_then(|json| serde_json::from_str::<Delta>(&json).ok()),
    };
    match delta {
        Some(delta) => of_delta(&delta),
        None => escape(content.trim()),
    }
}

/// How a line of a Delta is set, from the attributes of the newline ending
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Paragraph,
    Header(u64),
    Bullet,
    Ordered,
    Quote,
    Code,
}

impl Block {
    fn of(attributes: Option<&HashMap<String, serde_json::Value>>) -> Block {
        let Some(attributes) = attributes else {
            return Block::Paragraph;
        };
        if let Some(list) = attributes.get("list") {
            match list.as_str() {
                Some("ordered") => Block::Ordered,
                _ => Block::Bullet,
            }
        } else if let Some(level) = attributes.get("header").and_then(|level| level.as_u64()) {
            Block::Header(level.clamp(1, 6))
        } else if attributes.contains_key("blockquote") {
            Block::Quote
        } else if attributes.contains_key("code-block") {
            Block::Code
        } else {
            Block::Paragraph
        }
    }

    /// Whether lines of this kind run on from one another, with no blank
    /// line between them.
    fn runs_on(self) -> bool {
        matches!(self, Block::Bullet | Block::Ordered | Block::Code)
    }
}

/// The Markdown a Delta says.
fn of_delta(delta: &Delta) -> String {
    let mut lines: Vec<(Block, String)> = Vec::new();
    let mut line = String::new();

    for op in &delta.ops {
        match &op.insert {
            Some(Insert::Text(text)) => {
                let mut parts = text.split('\n').peekable();
                while let Some(part) = parts.next() {
                    line.push_str(&inline(part, op.attributes.as_ref()));
                    if parts.peek().is_some() {
                        // A newline ends the line, set as its attributes
                        // say; one within other text ends a paragraph.
                        let block = if text == "\n" {
                            Block::of(op.attributes.as_ref())
                        } else {
                            Block::Paragraph
                        };
                        lines.push((block, std::mem::take(&mut line)));
                    }
                }
            }
            Some(Insert::Embed(embed)) => {
                if !line.is_empty() {
                    lines.push((Block::Paragraph, std::mem::take(&mut line)));
                }
                if let Some(embedded) = embedded(embed) {
                    lines.push((Block::Paragraph, embedded));
                }
            }
            None => {}
        }
    }
    if !line.is_empty() {
        lines.push((Block::Paragraph, line));
    }

    write_blocks(&lines)
}

/// The lines of a Delta as Markdown blocks: a blank line between blocks,
/// but none between the items of a list or the lines of code.
fn write_blocks(lines: &[(Block, String)]) -> String {
    let mut out = String::new();
    let mut previous: Option<Block> = None;
    let mut number = 0;

    for (block, text) in lines {
        let text = text.trim_end();
        // An empty line, which the editor keeps for spacing, says nothing.
        if text.trim().is_empty() && *block != Block::Code {
            continue;
        }

        let continues = previous == Some(*block) && block.runs_on();
        if let Some(previous) = previous {
            if previous == Block::Code && !continues {
                out.push_str("```\n");
            }
            out.push_str(if continues { "" } else { "\n" });
        }

        number = if *block == Block::Ordered && continues {
            number + 1
        } else {
            1
        };

        match block {
            Block::Paragraph => out.push_str(&line_start(text)),
            Block::Header(level) => {
                out.push_str(&"#".repeat(*level as usize));
                out.push(' ');
                out.push_str(text);
            }
            Block::Bullet => {
                out.push_str("- ");
                out.push_str(text);
            }
            Block::Ordered => out.push_str(&format!("{number}. {text}")),
            Block::Quote => {
                out.push_str("> ");
                out.push_str(text);
            }
            Block::Code => {
                if !continues {
                    out.push_str("```\n");
                }
                out.push_str(text);
            }
        }
        out.push('\n');
        previous = Some(*block);
    }
    if previous == Some(Block::Code) {
        out.push_str("```\n");
    }

    out.trim_end().to_string()
}

/// A run of text as Markdown, with the inline formatting Markdown has.
fn inline(text: &str, attributes: Option<&HashMap<String, serde_json::Value>>) -> String {
    if text.is_empty() {
        return String::new();
    }
    let Some(attributes) = attributes else {
        return escape(text);
    };

    let has = |name: &str| {
        attributes
            .get(name)
            .is_some_and(|value| *value != serde_json::Value::Bool(false))
    };

    // Code is written as it is; anything else is escaped, and its emphasis
    // wraps it without the spaces at its ends, which would undo it.
    let mut result = if has("code") {
        format!("`{}`", text.replace('`', "'"))
    } else {
        let (lead, core, trail) = split_spaces(text);
        if core.is_empty() {
            return text.to_string();
        }
        let mut core = escape(core);
        if has("strike") {
            core = format!("~~{core}~~");
        }
        if has("italic") {
            core = format!("*{core}*");
        }
        if has("bold") {
            core = format!("**{core}**");
        }
        format!("{lead}{core}{trail}")
    };

    if let Some(url) = attributes
        .get("link")
        .and_then(|link| link.as_str())
        .and_then(safe_url)
    {
        result = format!("[{result}]({})", link_target(url));
    }
    result
}

/// What an embed says: an image, an image with its caption, or a button as
/// the link it is.
fn embedded(embed: &HashMap<String, serde_json::Value>) -> Option<String> {
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };

    if let Some(url) = embed
        .get("image")
        .and_then(|v| v.as_str())
        .and_then(safe_url)
    {
        return Some(format!("![]({})", link_target(url)));
    }
    if let Some(figure) = embed.get("figure") {
        let url = text(figure, "url");
        let url = safe_url(&url)?;
        let caption = text(figure, "caption");
        let image = format!("![{}]({})", escape(&caption), link_target(url));
        return Some(if caption.trim().is_empty() {
            image
        } else {
            format!("{image}\n*{}*", escape(caption.trim()))
        });
    }
    if let Some(button) = embed.get("button") {
        let url = text(button, "url");
        let label = text(button, "label");
        let url = safe_url(&url)?;
        if label.trim().is_empty() {
            return None;
        }
        return Some(format!("[{}]({})", escape(label.trim()), link_target(url)));
    }
    None
}

/// A paragraph's text, with what would make Markdown read it as a heading,
/// a list item or a quote escaped where it begins.
fn line_start(text: &str) -> String {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let after_digits = &text[digits..];
    if digits > 0 && (after_digits.starts_with(". ") || after_digits.starts_with(") ")) {
        return format!("{}\\{}", &text[..digits], after_digits);
    }
    let marker = text.starts_with('#')
        || text.starts_with("- ")
        || text.starts_with("+ ")
        || text.starts_with("> ")
        || text.starts_with('>');
    if marker {
        format!("\\{text}")
    } else {
        text.to_string()
    }
}

/// `text`'s leading spaces, what's between them, and its trailing spaces.
fn split_spaces(text: &str) -> (&str, &str, &str) {
    let core_start = text.len() - text.trim_start().len();
    let core_end = text.trim_end().len().max(core_start);
    (
        &text[..core_start],
        &text[core_start..core_end],
        &text[core_end..],
    )
}

/// A link's address, when it's one a page may link to: http, https, mailto
/// or tel, or a relative one; never `javascript:` and its kind.
fn safe_url(url: &str) -> Option<&str> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    let scheme_end = url.find([':', '/', '?', '#']);
    match scheme_end {
        Some(index) if url.as_bytes()[index] == b':' => {
            let scheme = url[..index].to_ascii_lowercase();
            ["http", "https", "mailto", "tel"]
                .contains(&scheme.as_str())
                .then_some(url)
        }
        _ => Some(url),
    }
}

/// An address as a Markdown link target: in angle brackets when it holds
/// what would end the target early.
fn link_target(url: &str) -> String {
    if url.contains([' ', '(', ')', '<', '>']) {
        format!("<{}>", url.replace('<', "%3C").replace('>', "%3E"))
    } else {
        url.to_string()
    }
}

/// `text` with the characters that Markdown would read as markup within a
/// line escaped, so that it reads as the text it is; see [`line_start`] for
/// those that are markup only where a line begins.
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '~') {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn delta(ops: serde_json::Value) -> String {
        serde_json::json!({ "ops": ops }).to_string()
    }

    #[test]
    fn paragraphs_are_set_apart_and_empty_lines_dropped() {
        let content = delta(serde_json::json!([
            { "insert": "First paragraph.\n\nSecond one.\n" }
        ]));

        check!(markdown(&content) == "First paragraph.\n\nSecond one.");
    }

    #[test]
    fn emphasis_and_links_are_kept() {
        let content = delta(serde_json::json!([
            { "insert": "Bring " },
            { "insert": "boots ", "attributes": { "bold": true } },
            { "insert": "and read " },
            { "insert": "the guide", "attributes": { "link": "https://example.org/guide" } },
            { "insert": ".\n" }
        ]));

        check!(
            markdown(&content)
                == "Bring **boots** and read [the guide](https://example.org/guide)."
        );
    }

    #[test]
    fn lists_run_on_and_are_numbered() {
        let content = delta(serde_json::json!([
            { "insert": "Steps\n", "attributes": null },
            { "insert": "Sign up" },
            { "insert": "\n", "attributes": { "list": "ordered" } },
            { "insert": "Show up" },
            { "insert": "\n", "attributes": { "list": "ordered" } },
            { "insert": "After" },
            { "insert": "\n", "attributes": { "header": 2 } }
        ]));

        check!(markdown(&content) == "Steps\n\n1. Sign up\n2. Show up\n\n## After");
    }

    #[test]
    fn a_dangerous_link_is_left_as_its_text() {
        let content = delta(serde_json::json!([
            { "insert": "click", "attributes": { "link": "javascript:alert(1)" } },
            { "insert": "\n" }
        ]));

        check!(markdown(&content) == "click");
    }

    #[test]
    fn markdown_characters_in_text_are_escaped() {
        check!(escape("5 * 3 = [fifteen]") == "5 \\* 3 = \\[fifteen\\]");
    }

    #[test]
    fn a_paragraph_that_would_read_as_a_list_is_kept_a_paragraph() {
        check!(line_start("- not a list") == "\\- not a list");
        check!(line_start("2026. A year") == "2026\\. A year");
        check!(line_start("#hashtag") == "\\#hashtag");
        check!(line_start("plain") == "plain");
    }

    #[test]
    fn nothing_stored_says_nothing() {
        check!(markdown("") == "");
        check!(markdown("   ") == "");
    }
}
