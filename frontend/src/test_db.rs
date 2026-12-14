//! Scratch databases for tests: in memory, with the extension the
//! application loads, and migrated as the frontend's own database is.

use sqlx::{
    Connection, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use tokio::sync::OnceCell;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// A connection with the extension loaded, opened once and never closed.
///
/// SQLite unloads an extension, and the libraries it brought (PROJ among
/// them), when the last connection that loaded it closes. A test's pool
/// closes its connection on a thread of its own, so the last one could
/// close while the process was exiting, and PROJ's finalizers then ran
/// alongside `exit`'s and crashed it, after every test had passed. Held
/// open, the extension stays loaded until the process is gone. The
/// application's own pool is never closed, so it has no such race.
static EXTENSION_KEPT: OnceCell<()> = OnceCell::const_new();

/// A scratch database, migrated up to (but not including) `before`, or
/// fully when it is `None`.
pub async fn database(before: Option<i64>) -> SqlitePool {
    // SAFETY: mod_spatialite is a trusted extension, the same one the
    // application loads.
    let options = unsafe { SqliteConnectOptions::new().extension("mod_spatialite") };

    EXTENSION_KEPT
        .get_or_init(|| async {
            let kept = SqliteConnection::connect_with(&options.clone().filename(":memory:"))
                .await
                .unwrap();
            std::mem::forget(kept);
        })
        .await;

    // One connection, because every connection to ":memory:" is a
    // database of its own.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options.filename(":memory:"))
        .await
        .unwrap();

    // Made by common::shared::init before the migrations run.
    sqlx::query(
        r#"create table "misc" ("key" text primary key not null, "value" any not null) strict"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    migrate(&pool, |version| {
        before.is_none_or(|before| version < before)
    })
    .await;

    pool
}

/// Run the migrations whose versions `wanted` picks, in order.
pub async fn migrate(pool: &SqlitePool, wanted: impl Fn(i64) -> bool) {
    for migration in MIGRATOR
        .iter()
        .filter(|migration| wanted(migration.version))
    {
        sqlx::raw_sql(migration.sql.clone())
            .execute(pool)
            .await
            .unwrap_or_else(|err| panic!("migration {} failed: {err}", migration.version));
    }
}
