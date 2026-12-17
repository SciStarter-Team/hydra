//! Search: the header's search box, which suggests pages as the visitor
//! types (`/-search/autocomplete`), and the finders, in their own modules:
//! the Project Finder ([`projects`]) and the Event Finder ([`events`]), both
//! searching through [`query`], which the public `/p/finder` API
//! ([`legacy_api`]), the concierge and the home page share.

use anyhow::Error;
use common::shared::db;
use poem::{Endpoint, Response, Result, Route, get, handler, web::Query};
use sailfish::TemplateOnce;
use serde::Deserialize;

pub mod card;
pub mod events;
pub mod featured;
pub mod legacy_api;
pub mod link;
pub mod location;
pub mod pager;
pub mod params;
pub mod projects;
pub mod query;
mod synonyms;
pub mod view;
pub mod when;

#[cfg(test)]
pub(crate) mod fixtures;

/// A suggestion the header's search makes: what it's called, what kind of
/// page it is ("Project", "Featured"), and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub title: String,
    pub kind: String,
    pub link: String,
}

impl SearchResult {
    /// The page at `slug`, found by the search, of the type the index gives
    /// it.
    fn found(slug: &str, entity_type: &str, title: String) -> SearchResult {
        let kind = match entity_type.to_lowercase().as_str() {
            "project" => "Project",
            "event" => "Event",
            _ => "Page",
        };
        SearchResult {
            title,
            link: format!("{}{}", path_prefix_for(kind), slug),
            kind: kind.to_owned(),
        }
    }
}

/// The header's suggestions: the featured pages that fit what was typed
/// ([`featured`]), then what the search `found`, but for a page that's
/// featured already.
fn featured_first(
    featured: Vec<&featured::FeaturedResult>,
    found: Vec<SearchResult>,
) -> Vec<SearchResult> {
    let mut seen: std::collections::HashSet<String> = featured
        .iter()
        .map(|result| result.link.to_ascii_lowercase())
        .collect();
    featured
        .into_iter()
        .map(|result| SearchResult {
            title: result.label.clone(),
            kind: featured::KIND.to_owned(),
            link: result.link.clone(),
        })
        .chain(
            found
                .into_iter()
                .filter(|result| seen.insert(result.link.to_ascii_lowercase())),
        )
        .take(SUGGESTED)
        .collect()
}

/// How many suggestions the header lists at most.
const SUGGESTED: usize = 20;

/// Map an entity-type label to its URL path prefix. Accepts both the
/// stored kind name (`Project`/`Event`) and the autocomplete display
/// label, so it works for every search result type.
fn path_prefix_for(entity_type: &str) -> &'static str {
    match entity_type {
        "Project" => "/projects/",
        "Event" => "/events/",
        _ => "/",
    }
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
}

#[derive(Debug, TemplateOnce)]
#[template(path = "search/autocomplete_results.stpl.html")]
pub struct SearchAutocompleteResults {
    pub results: Vec<SearchResult>,
}

/// Build a safe FTS5 prefix-match query from raw user input.
///
/// The result is always passed as a bind parameter to `MATCH`, so it cannot
/// inject SQL. It is, however, interpreted as an FTS5 *query expression*, in
/// which `"`, `*`, `:`, `(`, and words like `OR`/`NEAR` are operators. Passing
/// raw user text lets a user inject those operators (causing query errors / mild
/// DoS or altering matching). Wrapping the text in a double-quoted string
/// (escaping embedded quotes) and appending `*` treats it as a literal prefix
/// search — a quoted string followed by `*` is a valid FTS5 prefix token.
pub fn fts5_prefix_query(input: &str) -> String {
    let escaped = input.trim().replace('"', "\"\"");
    format!("\"{}\"*", escaped)
}

/// What the site's search looks for when `input` is typed: it as a prefix
/// ([`fts5_prefix_query`]), or any phrase taken as it ([`synonyms`]).
fn site_search_query(input: &str) -> String {
    query::either(
        synonyms::phrases_for(input.trim())
            .iter()
            .map(|phrase| fts5_prefix_query(phrase)),
    )
}

/// Whether an `entities_fts` match is in the entity's name: bm25 counting only
/// the title column is negative exactly when the title matched. Name matches
/// rank ahead of matches found only in the rest of the text, as on orrery.
const FTS_TITLE_MATCH: &str = "(bm25(entities_fts, 0.0, 0.0, 0.0, 1.0, 0.0) < 0.0)";

/// The relevance of an `entities_fts` match, lower being better: bm25 with the
/// title weighted ten times the summary, which holds far more text.
const FTS_RELEVANCE: &str = "bm25(entities_fts, 0.0, 0.0, 0.0, 10.0, 1.0)";

/// What the site's search finds for the FTS5 query `search_term`: published
/// entities, best first, but what's tagged
/// [`NOT_IN_SEARCH`](crate::tag::NOT_IN_SEARCH), as orrery's header search
/// keeps it out.
///
/// This selects columns directly from an FTS5 virtual table. The
/// compile-time `query!` macro cannot describe FTS5 virtual-table columns
/// under sqlx 0.9 (the describe path recurses without terminating), so it's
/// the runtime builder, read with an explicit row type ([`EntityFtsRow`]).
fn entities_query(search_term: String) -> sqlx::QueryBuilder<sqlx::Sqlite> {
    let mut qb: sqlx::QueryBuilder<sqlx::Sqlite> = sqlx::QueryBuilder::new(
        "SELECT f.slug, f.entity_type, f.title \
         FROM entities_fts f \
         JOIN entities e ON f.slug = e.slug \
         WHERE entities_fts MATCH ",
    );
    qb.push_bind(search_term);
    qb.push(" AND e.publish = 1");
    crate::tag::push_not_kept_from_search(&mut qb, "project_tags", "project_id", "e.target");
    crate::tag::push_not_kept_from_search(&mut qb, "event_tags", "event_id", "e.target");
    qb.push(format!(
        " ORDER BY {FTS_TITLE_MATCH} DESC, {FTS_RELEVANCE} LIMIT {SUGGESTED}"
    ));
    qb
}

/// A row [`entities_query`] finds.
#[derive(sqlx::FromRow)]
struct EntityFtsRow {
    slug: Option<String>,
    entity_type: Option<String>,
    title: Option<String>,
}

/// Search published entities using FTS
pub async fn search_entities(query: &str) -> Result<Vec<SearchResult>, Error> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }

    // Use FTS5 MATCH with prefix search
    let search_term = site_search_query(query);

    let rows = entities_query(search_term)
        .build_query_as::<EntityFtsRow>()
        .fetch_all(db())
        .await?;

    let results = rows
        .into_iter()
        .filter_map(|row| {
            Some(SearchResult::found(
                &row.slug?,
                &row.entity_type?,
                row.title?,
            ))
        })
        .collect();

    Ok(results)
}

/// What the header's search suggests for `query`: [`featured_first`], over
/// [`search_entities`].
pub async fn suggestions(query: &str) -> Result<Vec<SearchResult>, Error> {
    let found = search_entities(query).await?;
    let featured = featured::FeaturedResults::current().await;
    Ok(featured_first(featured.fitting(query), found))
}

pub fn routes() -> impl Endpoint {
    Route::new().at("/autocomplete", get(handle_search_autocomplete))
}

#[handler]
async fn handle_search_autocomplete(Query(query): Query<SearchQuery>) -> Result<Response> {
    let search_term = query.q.as_deref().unwrap_or("");

    let results = suggestions(search_term).await.map_err(|e| {
        tracing::error!("Search error: {}", e);
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    let template = SearchAutocompleteResults { results };

    let html = template.render_once().map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
    })?;

    Ok(Response::builder().content_type("text/html").body(html))
}

/// Convert a description stored in any supported format — Quill Delta JSON,
/// HTML, or Markdown — into plain text, stripping formatting and truncating to
/// `max_len` characters. Descriptions are increasingly stored as Delta, so
/// printing the raw string would show JSON; normalize to Delta and extract a
/// formatting-free excerpt instead. Shared by finder snippets and featured
/// cards so both render Delta descriptions identically.
pub(crate) fn description_excerpt(desc: &str, max_len: usize) -> String {
    match common::quill::to_delta(desc, None) {
        Ok(delta) => common::quill::delta_to_excerpt(&delta, max_len),
        Err(_) => {
            let trimmed = desc.trim();
            if trimmed.chars().count() > max_len {
                format!("{}...", trimmed.chars().take(max_len).collect::<String>())
            } else {
                trimmed.to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePool, SqlitePoolOptions};

    use super::description_excerpt;

    #[test]
    fn featured_pages_lead_the_suggestions_and_are_not_suggested_twice() {
        use super::{
            SearchResult,
            featured::{FeaturedResult, FeaturedResults},
            featured_first,
        };

        let featured = FeaturedResults::new(vec![FeaturedResult {
            label: "Citizen Science Month".into(),
            link: "/CitizenScienceMonth".into(),
            terms: vec!["csm".into()],
            position: 1,
        }]);
        let found = vec![
            SearchResult::found("csm-kit", "project", "CSM Kit".into()),
            SearchResult::found(
                "citizensciencemonth",
                "page",
                "Citizen Science Month".into(),
            ),
        ];

        let suggested = featured_first(featured.fitting("csm"), found.clone());
        check!(
            suggested
                == vec![
                    SearchResult {
                        title: "Citizen Science Month".into(),
                        kind: "Featured".into(),
                        link: "/CitizenScienceMonth".into(),
                    },
                    SearchResult {
                        title: "CSM Kit".into(),
                        kind: "Project".into(),
                        link: "/projects/csm-kit".into(),
                    },
                ]
        );
        check!(featured_first(featured.fitting("owls"), found.clone()) == found);
    }

    #[test]
    fn delta_description_renders_as_plain_text() {
        let delta = r#"{"ops":[{"insert":"Fight malaria from home by analyzing images.\n"}]}"#;
        let snippet = description_excerpt(delta, 200);
        check!(snippet == "Fight malaria from home by analyzing images.");
        check!(!snippet.contains('{'));
    }

    #[test]
    fn html_description_is_stripped_to_text() {
        let snippet = description_excerpt("<p>Hello <strong>world</strong></p>", 200);
        check!(snippet.contains("Hello"));
        check!(snippet.contains("world"));
        check!(!snippet.contains('<'));
    }

    #[test]
    fn plain_text_passes_through() {
        check!(description_excerpt("Just plain text", 200) == "Just plain text");
    }

    /// A scratch database with the columns `entities_fts_documents` reads and
    /// the index, view and triggers as the migrations that define them leave
    /// them.
    async fn fts_database() -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(":memory:"))
            .await
            .unwrap();

        sqlx::raw_sql(
            "CREATE TABLE entities (slug TEXT, kind TEXT, target TEXT, publish BOOLEAN NOT NULL DEFAULT 1);
             CREATE TABLE projects (project_id TEXT, name TEXT, presenter TEXT DEFAULT '',
                 description TEXT DEFAULT '', goal TEXT DEFAULT '', task TEXT DEFAULT '',
                 search_terms TEXT DEFAULT '', tags_text TEXT DEFAULT '', url TEXT DEFAULT '',
                 origin TEXT NOT NULL DEFAULT '', limited_to TEXT NOT NULL DEFAULT '');
             CREATE TABLE events (event_id TEXT, name TEXT, presenter TEXT DEFAULT '',
                 entirely_online INTEGER DEFAULT 0, location_name TEXT DEFAULT '',
                 description TEXT DEFAULT '', tags_text TEXT DEFAULT '',
                 limited_to TEXT NOT NULL DEFAULT '');
             CREATE TABLE choice_assignments (target TEXT, list TEXT, value TEXT);
             CREATE TABLE choice_values (list TEXT, slug TEXT, name TEXT, position INTEGER);
             CREATE VIEW choice_names (target, list, value, name, position) AS
                 SELECT a.target, a.list, a.value, v.name, v.position
                 FROM choice_assignments a
                 JOIN choice_values v ON v.list = a.list AND v.slug = a.value;
             CREATE VIEW event_type_lists (list, rank) AS
                 VALUES ('EventFormat', 0), ('EventProgram', 1), ('EventVenue', 2);
             CREATE TABLE pagecontent (pagecontent_id TEXT, content BLOB, name TEXT, kind TEXT);
             CREATE TABLE project_tags (project_id TEXT, tag TEXT);
             CREATE TABLE event_tags (event_id TEXT, tag TEXT);
             CREATE VIRTUAL TABLE entities_fts USING fts5(
                 slug UNINDEXED, entity_type UNINDEXED, entity_id UNINDEXED, title, summary);",
        )
        .execute(&pool)
        .await
        .unwrap();

        for migration in [
            include_str!("../migrations/20261029192813_entities_fts_documents.sql"),
            include_str!(
                "../migrations/20261209112705_entities_fts_event_audience_and_choices.sql"
            ),
            include_str!(
                "../migrations/20261210152934_entities_fts_project_origin_event_place.sql"
            ),
            include_str!("../migrations/20261211180724_entities_fts_project_audience.sql"),
        ] {
            sqlx::raw_sql(migration).execute(&pool).await.unwrap();
        }

        pool
    }

    async fn add_project(pool: &SqlitePool, id: &str, name: &str, description: &str, url: &str) {
        sqlx::query("INSERT INTO entities (slug, kind, target) VALUES (?, 'Project', ?)")
            .bind(id)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO projects (project_id, name, description, url) VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(description)
        .bind(url)
        .execute(pool)
        .await
        .unwrap();
    }

    /// The slugs `entities_fts` matches for `term`, a bare FTS5 query.
    async fn fts_matches(pool: &SqlitePool, term: &str) -> Vec<String> {
        sqlx::query_scalar("SELECT slug FROM entities_fts WHERE entities_fts MATCH ? ORDER BY slug")
            .bind(term)
            .fetch_all(pool)
            .await
            .unwrap()
    }

    /// The site's search finds what any phrase taken as the one typed is
    /// in; other lookups take what's typed literally.
    #[tokio::test]
    async fn the_site_search_finds_synonyms() {
        let pool = fts_database().await;
        add_project(&pool, "olli", "OLLI Stargazers", "", "").await;
        add_project(&pool, "osher", "Osher Moths", "", "").await;
        add_project(&pool, "owls", "Owl Watch", "", "").await;
        assert_eq!(
            fts_matches(&pool, &super::site_search_query("osher")).await,
            ["olli", "osher"]
        );
        assert_eq!(
            fts_matches(&pool, &super::fts5_prefix_query("osher")).await,
            ["osher"]
        );
        assert_eq!(
            fts_matches(&pool, &super::site_search_query("owl")).await,
            ["owls"]
        );
    }

    /// What's tagged to be kept out of searches isn't found by the site's.
    #[tokio::test]
    async fn the_site_search_leaves_out_what_is_kept_from_it() {
        let pool = fts_database().await;
        add_project(&pool, "moths", "Moth Night", "", "").await;
        add_project(&pool, "moth-training", "Moth Night Training", "", "").await;
        sqlx::raw_sql(
            "INSERT INTO project_tags VALUES ('moth-training', '_Internal-Not-In-Search'),
                                             ('moths', 'insects');",
        )
        .execute(&pool)
        .await
        .unwrap();
        let found: Vec<String> = super::entities_query(super::site_search_query("moth"))
            .build_query_as::<super::EntityFtsRow>()
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .filter_map(|row| row.slug)
            .collect();
        check!(found == ["moths"]);
    }

    /// An event is found by more about who it's for, and by the names of
    /// its event types and topics, which follow its picks and their names.
    #[tokio::test]
    async fn an_event_is_found_by_its_audience_types_and_topics() {
        let pool = fts_database().await;
        sqlx::raw_sql(
            "INSERT INTO choice_values VALUES ('EventFormat', 'hands-on', 'Hands-on Citizen Science', 1),
                                              ('Topic', 'birds', 'Birds', 1),
                                              ('Activity', 'hiking', 'Hiking', 1);
             INSERT INTO events (event_id, name, limited_to) VALUES ('owl', 'Owl Prowl', 'Girl Scout troops');
             INSERT INTO entities (slug, kind, target) VALUES ('owl-prowl', 'Event', 'owl');
             INSERT INTO choice_assignments VALUES ('owl', 'EventFormat', 'hands-on'),
                                                   ('owl', 'Topic', 'birds'),
                                                   ('owl', 'Activity', 'hiking');",
        )
        .execute(&pool)
        .await
        .unwrap();

        for term in ["troops", "birds", "\"citizen science\""] {
            assert_eq!(fts_matches(&pool, term).await, ["owl-prowl"], "{term}");
        }
        // Only an event's types and topics are its words.
        assert!(fts_matches(&pool, "hiking").await.is_empty());

        sqlx::raw_sql(
            "UPDATE choice_values SET name = 'Hands-on activities' WHERE slug = 'hands-on';
             DELETE FROM choice_assignments WHERE list = 'Topic';",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(fts_matches(&pool, "activities").await, ["owl-prowl"]);
        assert!(fts_matches(&pool, "\"citizen science\"").await.is_empty());
        assert!(fts_matches(&pool, "birds").await.is_empty());
    }

    /// A project is found by more about who it's for, as an event is, and
    /// follows its edits.
    #[tokio::test]
    async fn a_project_matches_by_who_its_for() {
        let pool = fts_database().await;
        add_project(&pool, "moths", "Moth Night", "", "").await;
        assert!(fts_matches(&pool, "teachers").await.is_empty());

        sqlx::query(
            "UPDATE projects SET limited_to = 'Classroom teachers' WHERE project_id = 'moths'",
        )
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(fts_matches(&pool, "teachers").await, ["moths"]);
    }

    #[tokio::test]
    async fn the_index_holds_description_text_and_url_hosts_and_follows_edits() {
        let pool = fts_database().await;
        add_project(
            &pool,
            "beluga",
            "Beluga Bits",
            r#"{"ops":[{"insert":"Classify "},{"insert":"whales","attributes":{"bold":true}},{"insert":{"image":"x.png"}},{"insert":"\n"}]}"#,
            "https://www.zooniverse.org/projects/stephenresearch/beluga-bits?tab=about",
        )
        .await;

        // The Delta's text is searchable; its JSON is not.
        assert_eq!(fts_matches(&pool, "whales").await, ["beluga"]);
        assert!(fts_matches(&pool, "attributes").await.is_empty());

        // The URL's host is searchable; its path and query are not.
        assert_eq!(fts_matches(&pool, "zooniverse").await, ["beluga"]);
        assert!(fts_matches(&pool, "projects").await.is_empty());
        assert!(fts_matches(&pool, "tab").await.is_empty());

        sqlx::query("UPDATE projects SET goal = 'narwhals' WHERE project_id = 'beluga'")
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(fts_matches(&pool, "narwhals").await, ["beluga"]);

        sqlx::query("UPDATE entities SET publish = 0 WHERE slug = 'beluga'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(fts_matches(&pool, "narwhals").await.is_empty());
    }

    #[tokio::test]
    async fn name_matches_rank_ahead_of_matches_elsewhere() {
        let pool = fts_database().await;
        add_project(
            &pool,
            "hosted",
            "Kelp Quest",
            "",
            "https://www.zooniverse.org/projects/x/kelp",
        )
        .await;
        add_project(
            &pool,
            "named",
            "Zooniverse Classroom",
            "",
            "https://example.org/",
        )
        .await;
        add_project(
            &pool,
            "mentioned",
            "Penguin Watch",
            "Classify penguins on Zooniverse. Zooniverse hosts it.",
            "",
        )
        .await;

        let ranked = sqlx::QueryBuilder::new(format!(
            "SELECT slug, {title_match} FROM entities_fts WHERE entities_fts MATCH 'zooniverse' \
             ORDER BY {title_match} DESC, {relevance}",
            title_match = super::FTS_TITLE_MATCH,
            relevance = super::FTS_RELEVANCE,
        ))
        .build_query_as::<(String, bool)>()
        .fetch_all(&pool)
        .await
        .unwrap();

        assert_eq!(ranked[0], ("named".to_string(), true));
        assert!(ranked[1..].iter().all(|(_, title_match)| !title_match));
        assert_eq!(ranked.len(), 3);
    }
}
