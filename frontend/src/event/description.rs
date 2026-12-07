//! An event's whole description, as orrery's `src/event/description.rs` makes
//! it. How to take part belongs in an event's description, but many events
//! hold it separately (`how_to_join`), as the partner API still takes it.

use crate::rich_text;

/// What an event says of itself: its description, then how to take part,
/// unless the description already says that. It's a stored rich-text field's
/// value, for the form to edit: the description as stored, when that's all of
/// it, and Markdown when the two are joined.
pub fn whole_description(description: &str, how_to_join: &str) -> String {
    joined(description, how_to_join, rich_text::editable).unwrap_or_else(|| description.to_owned())
}

/// The whole description as HTML that's safe to show. Each part is rendered
/// as it's stored, so that a list ending one isn't run into a list beginning
/// the other.
pub fn whole_html(description: &str, how_to_join: &str) -> String {
    let mut html = rich_text::html(description);
    if joined(description, how_to_join, rich_text::editable).is_some() {
        html.push_str(&rich_text::html(how_to_join));
    }
    html
}

/// The whole description as Markdown, for machines ([`rich_text::markdown`]).
pub fn whole_markdown(description: &str, how_to_join: &str) -> String {
    joined(description, how_to_join, rich_text::markdown)
        .unwrap_or_else(|| rich_text::markdown(description))
}

/// The two parts, each as `written`, in one; `None` when the description
/// says it all.
fn joined(description: &str, how_to_join: &str, written: fn(&str) -> String) -> Option<String> {
    let start = written(description).replace("\r\n", "\n");
    let start = start.trim_end();
    let end = written(how_to_join).replace("\r\n", "\n");
    let end = end.trim_matches('\n').trim_end();

    if end.trim().is_empty() || start.contains(end.trim()) {
        return None;
    }
    if start.is_empty() {
        return Some(end.to_owned());
    }
    Some(format!("{start}\n\n{}", apart_from(start, end)))
}

/// `next`, with its list marked so that it's a list of its own after
/// `previous`: Markdown makes one list of two that follow each other with
/// the same marker.
fn apart_from(previous: &str, next: &str) -> String {
    let last = previous
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty() && !line.starts_with([' ', '\t']))
        .and_then(list_marker)
        .map(|(_, marker)| marker);
    let first = next
        .lines()
        .next()
        .and_then(list_marker)
        .map(|(_, marker)| marker);

    let (Some(last), Some(first)) = (last, first) else {
        return next.to_owned();
    };
    if last != first {
        return next.to_owned();
    }
    let other = match first {
        '-' => "*",
        '.' => ")",
        ')' => ".",
        _ => "-",
    };

    let lines: Vec<String> = next
        .lines()
        .map(|line| match list_marker(line) {
            Some((at, marker)) if marker == first => {
                format!("{}{other}{}", &line[..at], &line[at + 1..])
            }
            _ => line.to_owned(),
        })
        .collect();
    lines.join("\n")
}

/// The marker of the list item that begins on `line`, and where in the line
/// it is: a bullet, or what follows an item's number.
fn list_marker(line: &str) -> Option<(usize, char)> {
    let at = line.bytes().take_while(u8::is_ascii_digit).count();
    let mut rest = line[at..].chars();
    let marker = rest.next()?;
    let marks = match at {
        0 => matches!(marker, '-' | '*' | '+'),
        1..=9 => matches!(marker, '.' | ')'),
        _ => false,
    };
    (marks && rest.next().is_none_or(char::is_whitespace)).then_some((at, marker))
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn how_to_take_part_ends_the_description() {
        check!(
            whole_description("Meet owls.\r\n\r\nFree.\r\n", "\r\nBring a light.\r\n")
                == "Meet owls.\n\nFree.\n\nBring a light."
        );
        check!(whole_description(" ", "Bring a light.") == "Bring a light.");
    }

    #[test]
    fn a_description_without_it_is_left_as_it_is() {
        check!(whole_description("Meet owls.\n", " \r\n") == "Meet owls.\n");
    }

    #[test]
    fn what_the_description_already_says_isnt_repeated() {
        let description = "Meet owls.\r\n\r\nBring a light.";
        check!(whole_description(description, "Bring a light.\n") == description);
    }

    #[test]
    fn its_list_is_apart_from_one_that_ends_the_description() {
        for (description, how_to_join) in [
            ("Included:\n- A guide\n- A quiz", "- Register\n- Attend"),
            ("Included:\n* A guide\n  and map", "* Register\n* Attend"),
            ("Agenda:\n\n1. Talk\n2. Walk", "1. Register\n2. Attend"),
        ] {
            let html = whole_html(description, how_to_join);
            let lists = html.matches("<ul").count() + html.matches("<ol").count();
            check!(lists == 2, "{html}");

            let separate = apart_from(description, how_to_join);
            check!(separate != how_to_join);
            check!(whole_description(description, how_to_join).ends_with(&separate));

            let written = rich_text::markdown(how_to_join);
            let separate = apart_from(&rich_text::markdown(description), &written);
            check!(separate != written);
            check!(whole_markdown(description, how_to_join).ends_with(&separate));
        }
    }

    #[test]
    fn emphasis_isnt_a_list() {
        check!(whole_description("*Free*", "*Bring* a light.") == "*Free*\n\n*Bring* a light.");
    }

    #[test]
    fn rich_text_is_joined_as_markdown() {
        let description = r#"{"ops":[{"insert":"Meet "},{"insert":"owls","attributes":{"bold":true}},{"insert":".\n"}]}"#;
        check!(
            whole_description(description, "<p>Bring <em>a light</em>.</p>")
                == "Meet **owls**.\n\nBring *a light*."
        );
        // Nothing to join leaves it rich text.
        let nothing = r#"{"ops":[{"insert":"\n"}]}"#;
        check!(whole_description(description, nothing) == description);
        check!(whole_html(description, nothing) == rich_text::html(description));
    }
}
