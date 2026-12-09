//! The test databases' projects and events, shared by the finders' tests
//! and the tests of what is stored with them.

use sqlx::SqlitePool;

/// Add a published, active project `id`, named `name`, with the columns
/// `set` assigns, if any.
pub async fn add_project(pool: &SqlitePool, id: &str, name: &str, set: &str) {
    sqlx::query("INSERT INTO entities (slug, kind, target, publish) VALUES (?, 'Project', ?, 1)")
        .bind(id)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO projects (project_id, authoritative, status, name, created) \
         VALUES (?, 1, 'Active', ?, '2026-01-01T00:00:00Z')",
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    update(pool, "projects", "project_id", id, set).await;
}

/// Add a published event `id`, named `name`, with the columns `set`
/// assigns, if any, and a session beginning `days` days from now.
pub async fn add_event(pool: &SqlitePool, id: &str, name: &str, days: i64, set: &str) {
    sqlx::query("INSERT INTO entities (slug, kind, target, publish) VALUES (?, 'Event', ?, 1)")
        .bind(id)
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO events (event_id, created, flagged, admin_notes, welcomed, page_creator_id, \
             name, description, origin, presenter, url, image, image_credit, how_to_join, \
             location_type, entirely_online, location_name, location_description, address, city, \
             zip, state, country) \
         VALUES (?1, '2026-01-01T00:00:00Z', 0, '', 0, '', ?2, '', '', '', '', '', '', '', \
             '', 0, '', '', '', '', '', '', '')",
    )
    .bind(id)
    .bind(name)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO event_instances (event_id, begin, \"end\") VALUES (?1, \
             strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?2), \
             strftime('%Y-%m-%dT%H:%M:%SZ', 'now', ?2, '+2 hours'))",
    )
    .bind(id)
    .bind(format!("{days:+} days"))
    .execute(pool)
    .await
    .unwrap();
    update(pool, "events", "event_id", id, set).await;
}

pub async fn update(pool: &SqlitePool, table: &str, key: &str, id: &str, set: &str) {
    if set.is_empty() {
        return;
    }
    // The tests' own fixed SQL.
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE {table} SET {set} WHERE {key} = ?"
    )))
    .bind(id)
    .execute(pool)
    .await
    .unwrap_or_else(|err| panic!("{set}: {err}"));
}

/// A box around a point, `half` degrees each way, as a region.
pub fn square(latitude: f64, longitude: f64, half: f64) -> String {
    let (west, east) = (longitude - half, longitude + half);
    let (south, north) = (latitude - half, latitude + half);
    format!(
        "regions = MultiPolygonFromText('MULTIPOLYGON((({west} {south}, {east} {south}, \
         {east} {north}, {west} {north}, {west} {south})))', 4326)"
    )
}

pub fn point(latitude: f64, longitude: f64) -> String {
    format!("point = MakePoint({longitude}, {latitude}, 4326)")
}
