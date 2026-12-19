//! How a search's words are read, as orrery's finder reads them: the typing
//! steps, synonyms, stopwords and the forms a word matches, by the rules and
//! lists of `frontend/search-words.json`.
//!
//! That file is a verbatim copy of orrery's `shared/search-words.json`, which
//! is the source: change it there and copy it here, never here alone. Its
//! `examples` and `synonym_examples` are tested on both sides, so the two
//! finders read a search alike.
//!
//! A search is read ([`read`]) as [`Term`]s: a synonym group the typed words
//! name, or a word. Each term is matched by any of its forms (singular and
//! plural alike), as a whole word. Only the last word of a search read as
//! it's typed, an autocomplete's, may be cut short, and so is matched by
//! the start its forms share as well ([`prefix`]): a search sent with a
//! button matches every word whole ([`Typing`]).

use std::collections::HashSet;
use std::sync::LazyLock;

use serde::Deserialize;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use super::query::PhraseMatch;

const SEARCH_WORDS_JSON: &str = include_str!("../../search-words.json");

/// The shortest start of a word a prefix tier matches by: anything shorter
/// would find too much ("bus" as "bu" finds "butterfly").
const SHORTEST_PREFIX: usize = 4;

/// The lists of `search-words.json`.
#[derive(Deserialize)]
struct SearchWords {
    stopwords: HashSet<String>,
    plural_exceptions: HashSet<String>,

    /// The groups of phrases taken as one another, as typed.
    synonyms: Vec<Vec<String>>,
}

/// The lists, with each synonym entry read into its words as a search's are.
struct Lists {
    stopwords: HashSet<String>,
    plural_exceptions: HashSet<String>,

    /// Each group's entries, as typed.
    synonyms: Vec<Vec<String>>,

    /// Each group's entries, each as its typed words: `18+` is `["18"]`.
    entries: Vec<Vec<Vec<String>>>,
}

static LISTS: LazyLock<Lists> = LazyLock::new(|| {
    let words: SearchWords = serde_json::from_str(SEARCH_WORDS_JSON)
        .expect("frontend/search-words.json should hold the search words");
    let entries = words
        .synonyms
        .iter()
        .map(|group| group.iter().map(|entry| typed(entry)).collect())
        .collect();
    Lists {
        stopwords: words.stopwords,
        plural_exceptions: words.plural_exceptions,
        synonyms: words.synonyms,
        entries,
    }
});

/// What's typed, as words: apostrophes deleted (so "children's" is one
/// word), lowercased, accents removed, and split into runs of letters and
/// digits. The full-text index reads what it holds the same way (unicode61,
/// which removes diacritics).
pub fn typed(text: &str) -> Vec<String> {
    let folded: String = without_apostrophes(text)
        .to_lowercase()
        .nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `text` with its apostrophes (`'` and `’`) deleted, as everything searched
/// has them deleted (migration 20261218192722), so that a search sent to the
/// index as text finds "childrens" however it's typed.
pub fn without_apostrophes(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '\'' | '’')).collect()
}

/// Whether `stem` ends in what takes `-es` for its plural.
fn takes_es(stem: &str) -> bool {
    ["ch", "sh", "x", "ss", "z"]
        .iter()
        .any(|ending| stem.ends_with(ending))
}

/// The singulars `word` may be the plural of, or `word` itself when it's
/// none's.
fn singulars(word: &str) -> Vec<String> {
    let candidates: Vec<String> = if let Some(stem) = word.strip_suffix("ies") {
        vec![format!("{stem}y"), format!("{stem}ie")]
    } else if let Some(stem) = word.strip_suffix("es").filter(|stem| takes_es(stem)) {
        vec![stem.to_owned(), format!("{stem}e")]
    } else if let Some(stem) = word.strip_suffix('s').filter(|_| !word.ends_with("ss")) {
        vec![stem.to_owned()]
    } else {
        Vec::new()
    };

    // A singular is a word: "s" and "ies" are no plural of nothing.
    match candidates.iter().all(|singular| !singular.is_empty()) && !candidates.is_empty() {
        true => candidates,
        false => vec![word.to_owned()],
    }
}

/// The plural of `singular`.
fn plural(singular: &str) -> String {
    let consonant_y = singular.strip_suffix('y').is_some_and(|stem| {
        stem.chars()
            .last()
            .is_some_and(|c| c.is_alphabetic() && !"aeiou".contains(c))
    });
    if consonant_y {
        format!("{}ies", &singular[..singular.len() - 1])
    } else if takes_es(singular) {
        format!("{singular}es")
    } else {
        format!("{singular}s")
    }
}

/// Whether `word`, as [`typed`] reads it, is a stopword: one a search
/// leaves out, unless it asks for nothing else.
pub fn is_stopword(word: &str) -> bool {
    LISTS.stopwords.contains(word)
}

/// The forms of a typed `word` that match it, sorted: the word, each
/// singular it may be the plural of, and each of those with `s` and in its
/// plural. A word in the plural exceptions ("news", "species") is only
/// itself.
pub fn forms(word: &str) -> Vec<String> {
    let mut forms = vec![word.to_owned()];
    if !LISTS.plural_exceptions.contains(word) {
        for singular in singulars(word) {
            forms.push(format!("{singular}s"));
            forms.push(plural(&singular));
            forms.push(singular);
        }
    }
    forms.sort();
    forms.dedup();
    forms
}

/// The start a prefix tier matches a typed `word` by: the longest all its
/// forms share, so that "family" and "families" are both `famil`. None when
/// that's shorter than [`SHORTEST_PREFIX`], and the word stays whole.
pub fn prefix(word: &str) -> Option<String> {
    let forms = forms(word);
    let first: Vec<char> = forms[0].chars().collect();
    let shared = forms[1..].iter().fold(first.len(), |shared, form| {
        first
            .iter()
            .zip(form.chars())
            .take(shared)
            .take_while(|(a, b)| *a == b)
            .count()
    });
    (shared >= SHORTEST_PREFIX).then(|| first[..shared].iter().collect())
}

/// One thing a search asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Term {
    /// A synonym group, by its place in the list: any of its entries.
    Group(usize),

    /// A word, as typed.
    Word(String),
}

impl Term {
    /// The term as an FTS5 query, matching as `how` says. A group's entries
    /// match as phrases whose last word takes its forms; a group isn't
    /// matched by a prefix.
    pub fn fts(&self, how: PhraseMatch) -> String {
        match self {
            Term::Group(group) => either(
                LISTS.entries[*group]
                    .iter()
                    .filter_map(|entry| entry.split_last())
                    .flat_map(|(last, before)| {
                        forms(last).into_iter().map(move |form| {
                            let mut words = before.to_vec();
                            words.push(form);
                            fts_string(&words.join(" "))
                        })
                    }),
            ),
            Term::Word(word) => match (how, prefix(word)) {
                (PhraseMatch::Prefix, Some(prefix)) => format!("{}*", fts_string(&prefix)),
                _ => either(forms(word).iter().map(|form| fts_string(form))),
            },
        }
    }
}

/// `text` as an FTS5 string, which FTS5 takes literally: it is always bound,
/// so it can't inject SQL, but unquoted its `"`, `*`, `:`, `(` and words like
/// `OR` would be FTS5 operators.
pub fn fts_string(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

/// An FTS5 query matching any of `alternatives`.
pub fn either(alternatives: impl Iterator<Item = String>) -> String {
    let alternatives: Vec<String> = alternatives.collect();
    match alternatives.as_slice() {
        [one] => one.clone(),
        _ => format!("({})", alternatives.join(" OR ")),
    }
}

/// Whether a search's last word may be only partly typed, as orrery's
/// `words::Typing`. A search sent with a button has its words finished; a
/// search read as it's typed (an autocomplete) may have its last word cut
/// short, "pollin" on the way to "pollinators". "rocks" sent with a button
/// means rocks, not "rocket", "rocky" or "Rockhampton".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typing {
    Finished,
    Unfinished,
}

/// A search as it's read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// What it asks for, each once.
    pub terms: Vec<Term>,

    /// Which of `terms` may be found by its start as well as whole: the
    /// last word of a search that's still being typed, when it's a word of
    /// its own. In a finished search, none.
    pub by_start: Option<usize>,
}

impl Reading {
    /// The `at`th term as an FTS5 query, matched as `how` says when it may
    /// be found by its start ([`Reading::by_start`]); whole otherwise.
    pub fn fts(&self, at: usize, how: PhraseMatch) -> String {
        let how = match self.by_start == Some(at) {
            true => how,
            false => PhraseMatch::WholeWord,
        };
        self.terms[at].fts(how)
    }

    /// Each term as an FTS5 query, matched as `how` says, as
    /// [`Reading::fts`] matches it.
    pub fn each_fts(&self, how: PhraseMatch) -> impl Iterator<Item = String> + '_ {
        (0..self.terms.len()).map(move |at| self.fts(at, how))
    }
}

/// What a search asks for: the synonym groups its typed words name, where
/// they name them, and the rest of its words, but the stopwords. When
/// nothing else is left, its words as typed ("projects"). Each term once,
/// however often it's typed: "bird birds" asks for one thing. Its last
/// word may be found by its start too while it's `Unfinished`, when it's a
/// word of its own: not a stopword left out, nor part of a synonym group's
/// entry. As orrery's `words::read`.
pub fn read(search: &str, typing: Typing) -> Reading {
    let typed = typed(search);
    let mut terms = Vec::new();
    let mut at = 0;
    let mut last_is_a_word = false;
    while at < typed.len() {
        match synonym_at(&typed[at..]) {
            Some((group, length)) => {
                terms.push(Term::Group(group));
                at += length;
                last_is_a_word = false;
            }
            None => {
                terms.push(Term::Word(typed[at].clone()));
                at += 1;
                last_is_a_word = true;
            }
        }
    }

    let kept: Vec<Term> = terms
        .iter()
        .filter(|term| !matches!(term, Term::Word(word) if is_stopword(word)))
        .cloned()
        .collect();
    let mut terms = if kept.is_empty() { terms } else { kept };

    let mut seen = HashSet::new();
    terms.retain(|term| seen.insert(term.fts(PhraseMatch::WholeWord)));

    // The term the last word is, which may be one typed before it in
    // another form ("bird birds").
    let by_start = match (typing, typed.last()) {
        (Typing::Unfinished, Some(last)) if last_is_a_word => {
            let last = Term::Word(last.clone()).fts(PhraseMatch::WholeWord);
            terms
                .iter()
                .position(|term| term.fts(PhraseMatch::WholeWord) == last)
        }
        _ => None,
    };

    Reading { terms, by_start }
}

/// The entries of the synonym group `group`, each as its typed words, in
/// the list's order: `18+` is `["18"]`.
pub fn entries(group: usize) -> &'static [Vec<String>] {
    &LISTS.entries[group]
}

/// The synonym group whose entry `typed` starts with, and how many words the
/// entry covers: the longest entry, of any group, that matches there. An
/// entry's word matches a typed word that is it, or whose forms it's among
/// ("teachers" is a form of "teacher").
fn synonym_at(typed: &[String]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (group, entries) in LISTS.entries.iter().enumerate() {
        for entry in entries {
            let length = entry.len();
            if length == 0 || length > typed.len() || best.is_some_and(|(_, best)| best >= length) {
                continue;
            }
            let matches = entry
                .iter()
                .zip(typed)
                .all(|(word, typed)| word == typed || forms(typed).contains(word));
            if matches {
                best = Some((group, length));
            }
        }
    }
    best
}

/// `phrase` and the phrases taken as it, as typed in the list: those in its
/// group, when the whole of it is one of a group's, whatever its case,
/// spacing, or the plural of its last word; otherwise just itself. The
/// site's header search reads its box so.
pub fn phrases_for(phrase: &str) -> Vec<String> {
    let key = comparable(phrase);
    LISTS
        .synonyms
        .iter()
        .find(|group| group.iter().any(|term| comparable(term) == key))
        .cloned()
        .unwrap_or_else(|| vec![phrase.to_owned()])
}

/// `phrase` in lower case, its words one space apart.
pub(super) fn spaced(phrase: &str) -> String {
    phrase
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// `phrase` as it's compared: [`spaced`], with its last word singular.
pub(super) fn comparable(phrase: &str) -> String {
    let words = spaced(phrase);
    match words.strip_suffix('s') {
        Some(singular) if !singular.is_empty() => singular.to_owned(),
        _ => words,
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[derive(Deserialize)]
    struct Examples {
        examples: Vec<FormsExample>,
        synonym_examples: Vec<SynonymExample>,
    }

    #[derive(Deserialize)]
    struct FormsExample {
        word: String,
        forms: Vec<String>,
        prefix: Option<String>,
    }

    #[derive(Deserialize)]
    struct SynonymExample {
        search: String,
        groups: Vec<usize>,
        rest: Vec<String>,
    }

    fn examples() -> Examples {
        serde_json::from_str(SEARCH_WORDS_JSON).unwrap()
    }

    /// The forms and prefixes orrery's finder gives, from the shared file.
    #[test]
    fn a_word_matches_the_forms_both_finders_give_it() {
        for example in examples().examples {
            let typed = typed(&example.word);
            check!(typed.len() == 1, "{}", example.word);
            let mut expected = example.forms.clone();
            expected.sort();
            check!(forms(&typed[0]) == expected, "{}", example.word);
            check!(prefix(&typed[0]) == example.prefix, "{}", example.word);
        }
    }

    /// The synonym groups and the words left, from the shared file.
    #[test]
    fn a_search_names_the_groups_and_words_both_finders_read_in_it() {
        for example in examples().synonym_examples {
            let terms = read(&example.search, Typing::Finished).terms;
            let groups: Vec<usize> = terms
                .iter()
                .filter_map(|term| match term {
                    Term::Group(group) => Some(*group),
                    Term::Word(_) => None,
                })
                .collect();
            let rest: Vec<String> = terms
                .iter()
                .filter_map(|term| match term {
                    Term::Word(word) => Some(word.clone()),
                    Term::Group(_) => None,
                })
                .collect();
            check!(groups == example.groups, "{}", example.search);
            check!(rest == example.rest, "{}", example.search);
        }
    }

    #[test]
    fn a_term_is_asked_for_once() {
        check!(read("bird birds BIRD", Typing::Finished).terms == vec![Term::Word("bird".into())]);
        check!(read("osher olli", Typing::Finished).terms == vec![Term::Group(6)]);
    }

    /// As orrery's test of the same name.
    #[test]
    fn only_the_last_word_of_an_unfinished_search_is_found_by_its_start() {
        let by_start = |search: &str, typing| {
            let reading = read(search, typing);
            reading.by_start.map(|at| reading.terms[at].clone())
        };
        check!(by_start("rocks", Typing::Finished) == None);
        check!(by_start("night pollin", Typing::Unfinished) == Some(Term::Word("pollin".into())));
        // A stopword typed last is left out of the search, so nothing is
        // being typed that it asks for.
        check!(by_start("birds for", Typing::Unfinished) == None);
        // Nor is a synonym group's word found by its start.
        check!(by_start("night birding", Typing::Unfinished) == None);
        // The last word may be a term typed before it in another form.
        check!(by_start("bird night birds", Typing::Unfinished) == Some(Term::Word("bird".into())));
    }

    #[test]
    fn a_search_with_no_words_asks_for_nothing() {
        check!(read("  !!! ", Typing::Finished).terms.is_empty());
    }

    #[test]
    fn a_word_matches_its_forms_whole_or_by_their_start() {
        let families = Term::Word("families".into());
        check!(
            families.fts(PhraseMatch::WholeWord)
                == r#"("familie" OR "families" OR "family" OR "familys")"#
        );
        check!(families.fts(PhraseMatch::Prefix) == r#""famil"*"#);

        // Too short a start stays whole.
        let ants = Term::Word("ants".into());
        check!(ants.fts(PhraseMatch::Prefix) == r#"("ant" OR "ants")"#);
    }

    #[test]
    fn a_group_matches_its_entries_with_either_number_of_their_last_word() {
        let osher = Term::Group(6);
        let whole = osher.fts(PhraseMatch::WholeWord);
        check!(
            whole
                == r#"("osher" OR "oshers" OR "olli" OR "ollis" OR "lifelong learning" OR "lifelong learnings")"#
        );
        check!(osher.fts(PhraseMatch::Prefix) == whole);

        // "18+" is typed as "18".
        check!(
            Term::Group(3)
                .fts(PhraseMatch::WholeWord)
                .starts_with(r#"("18" OR "18s" OR "18 and older""#)
        );
    }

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
