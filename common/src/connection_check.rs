//! Catching database connections that come back to the pool unfinished.
//!
//! A pooled connection should be idle between uses: no transaction open and
//! no statement part-way through. One that is not carries a read
//! transaction into whatever borrows it next, and in WAL mode that is
//! harmful twice over. Every read on it sees the database as it was when the
//! transaction began. And its next write fails at once with
//! `SQLITE_BUSY_SNAPSHOT` (517, "database is locked") as soon as anyone else
//! has committed, because SQLite cannot wait out a snapshot that is already
//! stale. The busy timeout covers a write that starts outside a
//! transaction, and nothing else.
//!
//! sqlx resets each statement it runs and tracks the transactions it began,
//! so a connection left like this is evidence of something else: a
//! transaction begun in raw SQL and never ended, or a statement that SQL run
//! by an extension left active. The pool checks every connection as it is
//! released, after anything queued on it has finished, and also each new
//! one once its extensions have loaded. A connection found unfinished is put
//! right and reported, with the SQL of any statement still active, which
//! names the culprit. A released one is then closed rather than reused.

use std::ffi::CStr;

use jiff::Timestamp;
use libsqlite3_sys::{
    SQLITE_OK, sqlite3, sqlite3_exec, sqlite3_get_autocommit, sqlite3_next_stmt, sqlite3_reset,
    sqlite3_sql, sqlite3_stmt_busy,
};
use sqlx::{SqliteConnection, pool::PoolConnectionMetadata};

/// The `after_release` hook: keeps a connection only if it came back idle.
pub(crate) fn after_release(
    conn: &mut SqliteConnection,
    _meta: PoolConnectionMetadata,
) -> futures::future::BoxFuture<'_, Result<bool, sqlx::Error>> {
    Box::pin(async move {
        let found = put_right(conn).await?;

        if found.is_empty() {
            return Ok(true);
        }

        report("came back to the pool", &found);

        Ok(false)
    })
}

/// The `after_connect` hook: a new connection should start idle, extensions
/// and all.
pub(crate) fn after_connect(
    conn: &mut SqliteConnection,
    _meta: PoolConnectionMetadata,
) -> futures::future::BoxFuture<'_, Result<(), sqlx::Error>> {
    Box::pin(async move {
        let found = put_right(conn).await?;

        if !found.is_empty() {
            report("was opened", &found);
        }

        Ok(())
    })
}

fn report(when: &str, found: &[String]) {
    eprintln!(
        "{} A database connection {when} unfinished, with {}",
        Timestamp::now(),
        found.join("; ")
    );
}

/// Describe what `conn` was in the middle of, ending each thing found: each
/// active statement is reset and an open transaction rolled back.
async fn put_right(conn: &mut SqliteConnection) -> Result<Vec<String>, sqlx::Error> {
    let mut handle = conn.lock_handle().await?;
    let db = handle.as_raw_handle().as_ptr();

    // SAFETY: the lock keeps the connection's worker off the handle while
    // it is held, so nothing else is using it.
    Ok(unsafe { put_right_raw(db) })
}

/// # Safety
///
/// `db` must be an open connection that nothing else uses during the call.
unsafe fn put_right_raw(db: *mut sqlite3) -> Vec<String> {
    let mut found = Vec::new();

    unsafe {
        let mut statement = sqlite3_next_stmt(db, std::ptr::null_mut());

        while !statement.is_null() {
            if sqlite3_stmt_busy(statement) != 0 {
                let sql = sqlite3_sql(statement);
                let sql = if sql.is_null() {
                    String::from("(no SQL text)")
                } else {
                    CStr::from_ptr(sql).to_string_lossy().into_owned()
                };

                found.push(format!("an active statement: {sql}"));
                sqlite3_reset(statement);
            }

            statement = sqlite3_next_stmt(db, statement);
        }

        if sqlite3_get_autocommit(db) == 0 {
            found.push(String::from("an open transaction"));

            let status = sqlite3_exec(
                db,
                c"ROLLBACK".as_ptr(),
                None,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );

            if status != SQLITE_OK {
                found.push(format!("which would not roll back (code {status})"));
            }
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use assert2::check;
    use futures::StreamExt;
    use sqlx::{
        Executor,
        sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions},
    };

    use super::*;

    async fn pool(dir: &tempfile::TempDir) -> SqlitePool {
        let options = SqliteConnectOptions::new()
            .filename(dir.path().join("t.sqlite"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .after_connect(after_connect)
            .after_release(after_release)
            .connect_with(options)
            .await
            .unwrap();

        pool.execute(r#"CREATE TABLE "t" ("n" INTEGER NOT NULL)"#)
            .await
            .unwrap();
        pool.execute(r#"INSERT INTO "t" VALUES (1), (2), (3)"#)
            .await
            .unwrap();

        pool
    }

    /// Whether the pool's one connection is in a transaction when lent out.
    async fn lent_in_transaction(pool: &SqlitePool) -> bool {
        let mut conn = pool.acquire().await.unwrap();
        let mut handle = conn.lock_handle().await.unwrap();

        unsafe { sqlite3_get_autocommit(handle.as_raw_handle().as_ptr()) == 0 }
    }

    #[tokio::test]
    async fn an_idle_connection_is_found_idle() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let mut conn = pool.acquire().await.unwrap();

        sqlx::query("SELECT * FROM t")
            .fetch_all(&mut *conn)
            .await
            .unwrap();

        check!(put_right(&mut conn).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_transaction_left_open_is_rolled_back_and_the_connection_closed() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;

        {
            let mut conn = pool.acquire().await.unwrap();
            sqlx::query("BEGIN").execute(&mut *conn).await.unwrap();
            sqlx::query("SELECT * FROM t")
                .fetch_all(&mut *conn)
                .await
                .unwrap();
        }

        // Release happens on a task of its own.
        tokio::time::sleep(Duration::from_millis(100)).await;

        check!(!lent_in_transaction(&pool).await);
    }

    #[tokio::test]
    async fn a_dropped_stream_is_not_mistaken_for_a_leak() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;

        {
            let mut rows = sqlx::query("SELECT * FROM t").fetch(&pool);
            let _ = rows.next().await;
        }

        let mut conn = pool.acquire().await.unwrap();
        check!(put_right(&mut conn).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_active_statement_is_named_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let pool = pool(&dir).await;
        let mut conn = pool.acquire().await.unwrap();

        {
            let mut handle = conn.lock_handle().await.unwrap();
            let db = handle.as_raw_handle().as_ptr();

            unsafe {
                let mut statement = std::ptr::null_mut();
                libsqlite3_sys::sqlite3_prepare_v2(
                    db,
                    c"SELECT n FROM t".as_ptr(),
                    -1,
                    &mut statement,
                    std::ptr::null_mut(),
                );
                libsqlite3_sys::sqlite3_step(statement);

                let found = put_right_raw(db);
                check!(found == vec![String::from("an active statement: SELECT n FROM t")]);
                check!(sqlite3_stmt_busy(statement) == 0);

                libsqlite3_sys::sqlite3_finalize(statement);
            }
        }
    }
}
