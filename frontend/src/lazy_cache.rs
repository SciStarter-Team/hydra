use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

use anyhow::Error;
use common::service::decode_structured_message;
use common::shared::{db, nats};
use common::timestring::TimeString;
use futures::{
    FutureExt, StreamExt,
    future::{BoxFuture, Shared},
};
use jiff::Timestamp;
use serde::de::DeserializeOwned;

/// A trait for values that can be lazily cached in SQLite.
///
/// Implementors define how to fetch a fresh value and how long
/// a cached value remains acceptable before a background refresh
/// is triggered.
pub trait LazyCached: Clone + Send + Sync + 'static {
    /// The cache key for this particular lookup
    /// (e.g., "participant_count:{project_id}")
    fn cache_key(&self) -> String;

    /// How long before a cached value is considered stale.
    /// Stale values are still returned immediately, but a background
    /// refresh is spawned.
    fn max_age(&self) -> Duration;

    /// Fetch a fresh value from the authoritative source
    /// (e.g., via a NATS request).
    fn fetch_fresh(&self) -> impl std::future::Future<Output = Result<String, Error>> + Send;
}

/// Look up a cached value.
///
/// - If cached and fresh: returns the value immediately.
/// - If cached but stale: returns the stale value immediately, and has it
///   refreshed in the background.
/// - If not cached at all: waits for it to be fetched and cached, and
///   returns it.
///
/// However many ask for a value at once, it's fetched once ([`fetching`]).
pub async fn get_cached<T: LazyCached>(source: &T) -> Result<String, Error> {
    match cached(source).await? {
        Some(value) => Ok(value),
        None => fetching(source).await.map_err(shared_error),
    }
}

/// Look up a cached value, as [`get_cached`] does, but wait no longer than
/// `wait` for one that isn't cached yet: `None` when it isn't there by
/// then. It's cached once it comes, for whoever asks next, which waits for
/// the same fetch.
pub async fn get_cached_within<T: LazyCached>(
    source: &T,
    wait: Duration,
) -> Result<Option<String>, Error> {
    if let Some(value) = cached(source).await? {
        return Ok(Some(value));
    }
    match tokio::time::timeout(wait, fetching(source)).await {
        Ok(fetched) => fetched.map(Some).map_err(shared_error),
        Err(_) => Ok(None),
    }
}

/// A fetch of a value and its caching, which everyone asking for it while
/// it runs shares.
type Fetch = Shared<BoxFuture<'static, Result<String, Arc<Error>>>>;

/// The fetches running, by cache key.
static FETCHING: LazyLock<Mutex<HashMap<String, Fetch>>> = LazyLock::new(Default::default);

/// `source`'s value fetched and cached: by the fetch already running for
/// it, if one is, else by one started now. It runs to the end, cached for
/// whoever asks next, whether or not anyone is still waiting for it.
fn fetching<T: LazyCached>(source: &T) -> Fetch {
    let key = source.cache_key();
    let mut running = FETCHING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(fetch) = running.get(&key) {
        return fetch.clone();
    }

    let source = source.clone();
    let finished = key.clone();
    let logged = key.clone();
    let fetch = async move {
        let fetched = get_fresh(&source).await.map_err(Arc::new);
        FETCHING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&finished);
        fetched
    }
    .boxed()
    .shared();
    running.insert(key, fetch.clone());

    let driven = fetch.clone();
    tokio::spawn(async move {
        if let Err(e) = driven.await {
            tracing::warn!(key = logged, "lazy cache fetch failed: {e:#}");
        }
    });
    fetch
}

fn shared_error(error: Arc<Error>) -> Error {
    anyhow::anyhow!("{error:#}")
}

/// What's cached for `source`, stale or not, with a stale value's refresh
/// under way; `None` when nothing is.
async fn cached<T: LazyCached>(source: &T) -> Result<Option<String>, Error> {
    let key = source.cache_key();

    let row = sqlx::query!(
        r#"SELECT value, updated_at FROM lazy_cache WHERE cache_key = ?"#,
        key
    )
    .fetch_optional(db())
    .await?;

    let Some(row) = row else {
        return Ok(None);
    };
    if let Ok(updated_at) = row.updated_at.parse::<Timestamp>() {
        let age = Timestamp::now().duration_since(updated_at).unsigned_abs();
        if age > source.max_age() {
            // Refreshed in the background, by the fetch already running if
            // there is one.
            drop(fetching(source));
        }
    }
    Ok(Some(row.value))
}

/// Push a scalar subquery reading `source`'s cached value, so that a query
/// built synchronously can use it.
///
/// It reads whatever is stored, stale or not, and NULL when nothing is: call
/// [`get_cached`] beforehand so there is a value and its refresh is
/// scheduled.
pub(crate) fn push_cached_value<T: LazyCached>(
    qb: &mut sqlx::QueryBuilder<sqlx::Sqlite>,
    source: &T,
) {
    qb.push("(SELECT value FROM lazy_cache WHERE cache_key = ");
    qb.push_bind(source.cache_key());
    qb.push(")");
}

/// A cached value whose source also announces it, to every instance at
/// once, whenever it may have changed. The announcement replaces what is
/// cached as it arrives, so a change is seen without waiting for the cached
/// value to go stale; `max_age` still bounds how long a missed announcement
/// is missed for.
pub trait Announced: LazyCached {
    /// The NATS subject the source announces on.
    const SUBJECT: &'static str;

    /// What the source announces, which is also what it answers when asked.
    type Value: DeserializeOwned;

    /// The cached form of `value`. `fetch_fresh` stores the source's answer
    /// in the same form.
    fn cache_value(value: Self::Value) -> Result<String, Error>;
}

/// Cache each value `source`'s source announces, for as long as the instance
/// runs. Every instance listens, since every instance has a cache of its own.
pub async fn follow<T: Announced>(source: T) {
    let key = source.cache_key();

    loop {
        match nats().subscribe(T::SUBJECT).await {
            Ok(mut announcements) => {
                while let Some(message) = announcements.next().await {
                    let stored = match decode_structured_message::<T::Value>(message) {
                        Ok(value) => match T::cache_value(value) {
                            Ok(value) => store_cached(&key, &value).await,
                            Err(e) => Err(e),
                        },
                        Err(e) => Err(e),
                    };

                    if let Err(e) = stored {
                        tracing::warn!(key, "lazy cache announcement not stored: {e}");
                    }
                }

                tracing::warn!(key, "lazy cache announcements ended; listening again");
            }
            Err(e) => tracing::warn!(key, "can't listen for lazy cache announcements: {e}"),
        }

        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// `source`'s value as its source has it now, which is cached in place of
/// what was: for a change this instance has just made, which it shows at
/// once rather than once the cached value goes stale.
pub async fn get_fresh<T: LazyCached>(source: &T) -> Result<String, Error> {
    let value = source.fetch_fresh().await?;
    store_cached(&source.cache_key(), &value).await?;
    Ok(value)
}

async fn store_cached(key: &str, value: &str) -> Result<(), Error> {
    let now = TimeString::now().to_string();

    sqlx::query!(
        r#"
        INSERT INTO lazy_cache (cache_key, value, updated_at)
        VALUES (?, ?, ?)
        ON CONFLICT (cache_key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at
        "#,
        key,
        value,
        now
    )
    .execute(db())
    .await?;

    Ok(())
}
