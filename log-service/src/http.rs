//! The HTTP client the syncs fetch from orrery, iNaturalist and Zooniverse
//! with.
//!
//! Every request it makes is bounded, so that a connection that stalls (a
//! server that stops answering, a network that changes under a long-lived
//! connection) fails the request instead of waiting on it forever. A sync
//! sees shutdown only between its requests, and shutdown waits for every
//! sync to finish, so one unbounded request could hold the service up
//! indefinitely. A request that runs out of time is an ordinary failure: the
//! sync tries again on its next round.

use std::time::Duration;

/// How long connecting may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a whole request may take, its body read included. A page of
/// a sync feed is at most a few megabytes.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// A client whose every request is bounded by [`REQUEST_TIMEOUT`].
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .expect("a client with timeouts builds as the default one does")
}
