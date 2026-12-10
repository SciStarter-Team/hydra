//! How the add forms' searches by name match what's typed, and what they
//! offer first: the pickers of projects and events to link to
//! (`crate::add::related`) and the tag suggestions (`crate::add`). A name
//! matches when it contains what's typed anywhere; those that start with it
//! come first, then those with a word that does, then the rest, each search
//! going on to its own order after that. Orrery's `NameMatch`
//! (src/places.rs) does the same.
//!
//! SQLite's LIKE ignores case for ASCII letters alone, where orrery's ILIKE
//! ignores it for every letter, so a name with an accented capital ("Étude")
//! isn't found by its lowercase ("étude") here.

use sqlx::{QueryBuilder, Sqlite};

/// What's typed, as LIKE patterns with LIKE's own wildcards in it escaped
/// (by `\`): a name that contains it, one that starts with it, and one with
/// a word that starts with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameMatch {
    contains: String,
    starts: String,
    word: String,
}

impl NameMatch {
    pub fn of(q: &str) -> NameMatch {
        let mut escaped = String::with_capacity(q.len());
        for c in q.chars() {
            if matches!(c, '\\' | '%' | '_') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        NameMatch {
            contains: format!("%{escaped}%"),
            starts: format!("{escaped}%"),
            word: format!("% {escaped}%"),
        }
    }

    /// The condition that `column` matches, to follow a `WHERE` or an `AND`.
    pub fn push_matches(&self, query: &mut QueryBuilder<Sqlite>, column: &str) {
        query.push(format!("{column} LIKE "));
        query.push_bind(self.contains.clone());
        query.push(" ESCAPE '\\'");
    }

    /// The first term of an `ORDER BY`, which puts a `column` that starts
    /// with what's typed first, then one with a word that does, then the
    /// rest. It's one rank, not one term for each, which would put a name
    /// that both starts with it and has a later word that does ahead of
    /// others that start with it. The search's own order follows, after a
    /// comma.
    pub fn push_order(&self, query: &mut QueryBuilder<Sqlite>, column: &str) {
        query.push(format!("CASE WHEN {column} LIKE "));
        query.push_bind(self.starts.clone());
        query.push(format!(" ESCAPE '\\' THEN 0 WHEN {column} LIKE "));
        query.push_bind(self.word.clone());
        query.push(" ESCAPE '\\' THEN 1 ELSE 2 END");
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    /// The names `q` finds among `names`, in the order it offers them, then
    /// by name.
    async fn found(names: &[&str], q: &str) -> Vec<String> {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE t (name TEXT NOT NULL)")
            .execute(&db)
            .await
            .unwrap();
        for name in names {
            sqlx::query("INSERT INTO t (name) VALUES (?)")
                .bind(name)
                .execute(&db)
                .await
                .unwrap();
        }
        let matched = NameMatch::of(q);
        let mut query = QueryBuilder::<Sqlite>::new("SELECT name FROM t WHERE ");
        matched.push_matches(&mut query, "name");
        query.push(" ORDER BY ");
        matched.push_order(&mut query, "name");
        query.push(", name");
        query
            .build_query_scalar::<String>()
            .fetch_all(&db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_name_starting_with_it_comes_first_then_one_with_a_word_that_does() {
        let names = [
            "Bullfrog Count",
            "Big Frog Day",
            "Frogwatch",
            "Toad Walk",
            "frog census",
        ];
        check!(
            found(&names, "frog").await
                == ["Frogwatch", "frog census", "Big Frog Day", "Bullfrog Count"]
        );
    }

    #[tokio::test]
    async fn what_is_typed_is_matched_as_it_is_not_as_a_pattern() {
        let names = ["100% Birds", "1000 Birds", "a_b", "axb"];
        check!(found(&names, "100%").await == ["100% Birds"]);
        check!(found(&names, "a_b").await == ["a_b"]);
    }
}
