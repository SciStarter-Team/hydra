//! A search's misspelt words, respelled as the words the finders' index
//! holds that are most like them, as orrery's `WordIndex::respelled`: what
//! the Project Finder offers ("Did you mean …?") when a search finds
//! nothing.
//!
//! The words are those of `entities_fts_vocabulary`, which reads the index
//! itself; how many projects and events a finder could list have each is
//! counted as best match counts it ([`corpus_counts`]), so a word only a
//! page or something unlisted has is never offered.

use std::cmp::Reverse;

use anyhow::Error;
use sqlx::SqlitePool;

use super::{
    query::{PhraseMatch, corpus_counts},
    words::{self, Term, fts_string, is_stopword},
};

/// The fewest letters a word can have to be respelled: a shorter one is
/// too near too many others to guess at.
const SHORTEST_RESPELLED: usize = 4;

/// `search`, its words in lower case, with each that nothing a finder could
/// list has in any of its forms spelled as the word most like it that
/// something has, if one is near enough ([`nearest_spelling`]); `None` when
/// no word needs it or none is near enough. Stopwords, words with digits
/// and words of fewer than [`SHORTEST_RESPELLED`] letters are kept as they
/// are.
pub(super) async fn respelled(pool: &SqlitePool, search: &str) -> Result<Option<String>, Error> {
    let mut typed = words::typed(search);
    let respellable: Vec<usize> = (0..typed.len())
        .filter(|at| {
            let word = &typed[*at];
            !is_stopword(word)
                && word.chars().count() >= SHORTEST_RESPELLED
                && !word.chars().any(|c| c.is_ascii_digit())
        })
        .collect();
    if respellable.is_empty() {
        return Ok(None);
    }

    let forms: Vec<String> = respellable
        .iter()
        .map(|at| Term::Word(typed[*at].clone()).fts(PhraseMatch::WholeWord))
        .collect();
    let (_, having) = corpus_counts(pool, &forms).await?;

    let mut changed = false;
    for (at, having) in respellable.into_iter().zip(having) {
        if having > 0 {
            continue;
        }
        if let Some(nearest) = nearest_spelling(pool, &typed[at]).await? {
            typed[at] = nearest;
            changed = true;
        }
    }
    Ok(changed.then(|| typed.join(" ")))
}

/// The word most like `word` that something a finder could list has: the
/// fewest letters added, taken away, changed or swapped with the next
/// ([`edits`]), at most one for a word of up to six letters and two for a
/// longer one; of those as near, the one the most have, then the first
/// alphabetically. Stopwords are never offered.
async fn nearest_spelling(pool: &SqlitePool, word: &str) -> Result<Option<String>, Error> {
    let letters: Vec<char> = word.chars().collect();
    let most = if letters.len() <= 6 { 1 } else { 2 };
    let vocabulary: Vec<String> = sqlx::query_scalar(
        "SELECT term FROM entities_fts_vocabulary WHERE length(term) BETWEEN ? AND ?",
    )
    .bind(letters.len().saturating_sub(most) as i64)
    .bind((letters.len() + most) as i64)
    .fetch_all(pool)
    .await?;

    let near: Vec<(usize, String)> = vocabulary
        .into_iter()
        .filter(|each| !is_stopword(each))
        .filter_map(|each| {
            let other: Vec<char> = each.chars().collect();
            edits(&letters, &other, most).map(|distance| (distance, each))
        })
        .collect();
    if near.is_empty() {
        return Ok(None);
    }

    let terms: Vec<String> = near.iter().map(|(_, each)| fts_string(each)).collect();
    let (_, having) = corpus_counts(pool, &terms).await?;
    Ok(near
        .into_iter()
        .zip(having)
        .filter(|(_, having)| *having > 0)
        .map(|((distance, each), having)| (distance, Reverse(having), each))
        .min()
        .map(|(_, _, each)| each))
}

/// How many letters have to be added, taken away, changed, or swapped with
/// the next to make `a` into `b` (their optimal string alignment distance),
/// when that's at most `most`.
fn edits(a: &[char], b: &[char], most: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > most {
        return None;
    }
    // Three rows of the table: two back, one back, and this one.
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let changed = usize::from(a[i - 1] != b[j - 1]);
            row[j] = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + changed);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(before[j - 2] + 1);
            }
        }
        if row.iter().all(|cost| *cost > most) {
            return None;
        }
        before = std::mem::replace(&mut last, row);
    }
    Some(last[b.len()]).filter(|cost| *cost <= most)
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::{search::fixtures::add_project, test_db::database};

    #[test]
    fn edits_count_additions_removals_changes_and_swaps() {
        let edits_of = |a: &str, b: &str| {
            let a: Vec<char> = a.chars().collect();
            let b: Vec<char> = b.chars().collect();
            edits(&a, &b, 2)
        };
        check!(edits_of("birds", "birds") == Some(0));
        check!(edits_of("brids", "birds") == Some(1));
        check!(edits_of("bird", "birds") == Some(1));
        check!(edits_of("bords", "birds") == Some(1));
        check!(edits_of("butterflys", "butterflies") == Some(2));
        check!(edits_of("frog", "butterflies") == None);
    }

    #[tokio::test]
    async fn a_word_nothing_has_is_respelled_as_the_nearest_that_something_has() {
        let pool = database(None).await;
        let described = |text: &str| format!("description = '{text}'");
        add_project(
            &pool,
            "butterflies",
            "Butterfly Count",
            &described("Count butterflies in the garden."),
        )
        .await;
        add_project(
            &pool,
            "walk",
            "Bird Walk",
            &described("Birds of the garden."),
        )
        .await;
        add_project(&pool, "count", "Bird Count", &described("Count birds.")).await;
        add_project(&pool, "bard", "Bard Reading", &described("Poems.")).await;
        // Only a hidden project has it, so it's no word to offer.
        add_project(&pool, "hidden", "Bords", "status = 'Hidden'").await;

        let respelled = async |search: &str| respelled(&pool, search).await.unwrap();
        check!(respelled("butterflis").await == Some("butterflies".to_owned()));
        // Found in its singular, "butterfly": nothing to respell.
        check!(respelled("butterflys").await == None);
        // "birds" and "bards" are each one change away: more have "birds".
        check!(respelled("Brids in the Gardn").await == Some("birds in the garden".to_owned()));
        check!(respelled("bords").await == Some("birds".to_owned()));
        // Known in some form, short, or too far from anything: kept.
        check!(respelled("bird garden").await == None);
        check!(respelled("brd").await == None);
        check!(respelled("astronomy").await == None);
    }
}
