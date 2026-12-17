//! Words a search takes as one another (Darlene's Event Finder
//! simplification, Dec 2026), as orrery's `src/finder/synonyms.rs`: a
//! phrase that's one of a group's finds what any of them is in. The searches
//! match a phrase as text, so this can't tell who may take part: "18+" finds
//! events that say "18 and older", not every event for adults.

/// The groups of phrases taken as one another, each in lower case. A
/// phrase's last word is matched singular or plural alike (the searches'
/// `fts_phrase`), so a group needs only one of those.
const SYNONYMS: &[&[&str]] = &[
    &["librarians", "library staff", "library training"],
    &["teachers", "educators", "k-12 teachers", "k–12 teachers"],
    &["teens", "teenagers", "youth"],
    &[
        "18+",
        "18 and older",
        "18 years and older",
        "18 years and up",
        "18 and up",
        "18 and over",
    ],
    &[
        "13+",
        "13 and older",
        "13 years and older",
        "13 years and up",
        "13 and up",
        "13 and over",
    ],
    &["girl scouts", "girl scout members", "girl scout troops"],
    &["osher", "olli", "lifelong learning"],
    &["ambassadors", "scistarter ambassador training"],
    &["birding", "birdwatching", "bird watching", "bird counts"],
];

/// `phrase` and the phrases taken as it: those in its group, when it's one
/// of a group's, whatever its case, spacing, or the plural of its last word;
/// otherwise just itself.
pub fn phrases_for(phrase: &str) -> Vec<String> {
    let key = comparable(phrase);
    SYNONYMS
        .iter()
        .find(|group| group.iter().any(|term| comparable(term) == key))
        .map(|group| group.iter().map(|term| (*term).to_owned()).collect())
        .unwrap_or_else(|| vec![phrase.to_owned()])
}

/// `phrase` in lower case, its words one space apart.
pub(super) fn words(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `phrase` as it's compared: [`words`], with its last word singular.
pub(super) fn comparable(phrase: &str) -> String {
    let words = words(phrase);
    match words.strip_suffix('s') {
        Some(singular) if !singular.is_empty() => singular.to_owned(),
        _ => words,
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn a_phrase_in_a_group_is_taken_as_every_phrase_in_it() {
        check!(
            phrases_for("Librarians") == vec!["librarians", "library staff", "library training"]
        );
        check!(phrases_for("  library   STAFF ") == phrases_for("librarians"));
        check!(phrases_for("librarian") == phrases_for("librarians"));
        check!(phrases_for("OLLI") == phrases_for("Osher"));
        check!(phrases_for("18+").contains(&"18 and older".to_owned()));
    }

    #[test]
    fn any_other_phrase_is_only_itself() {
        check!(phrases_for("owls") == vec!["owls"]);
        check!(phrases_for("library") == vec!["library"]);
    }
}
