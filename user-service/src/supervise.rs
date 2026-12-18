//! Keeping the service's background tasks running through panics.
//!
//! The syncs treat a failure partway through a round as the end of that
//! round: most of their database writes `expect` success. That is sound
//! for each one alone, because a sync keeps its place in the database and
//! only moves it past rows it has saved, so starting it again resumes where
//! it left off. What a panic must not do is stop the sync for good, which
//! is what an unsupervised `tokio::spawn` makes of it: the task ends, and
//! nothing notices until the next restart of the service. A lock that a
//! busy moment holds past the busy timeout is enough to cause it.

use std::{future::Future, time::Duration};

use tokio::{
    task::{AbortHandle, JoinHandle},
    time::sleep,
};

/// How long a task that panicked waits before it starts again, so that
/// whatever stopped it (most often a busy database) has time to pass.
const RESTART_PAUSE: Duration = Duration::from_secs(60);

/// Run the task `start` makes, and start a new one whenever it panics.
///
/// A task that returns has finished, and is not started again. Aborting
/// the returned handle stops the task that is running as well.
pub fn supervise<F, Fut>(name: &'static str, start: F) -> JoinHandle<()>
where
    F: Fn() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let task = tokio::spawn(start());
            let _stop_with_supervisor = AbortOnDrop(task.abort_handle());

            match task.await {
                Ok(()) => return,
                Err(error) if error.is_panic() => {
                    eprintln!(
                        "{name} stopped by a panic; starting it again in {} seconds",
                        RESTART_PAUSE.as_secs()
                    );
                    sleep(RESTART_PAUSE).await;
                }
                Err(_) => return,
            }
        }
    })
}

/// Aborts a task when dropped, so that aborting the supervisor, which
/// drops its pending `await`, stops the task it was watching too.
struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use assert2::check;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_task_that_panics_is_started_again() {
        let starts = Arc::new(AtomicUsize::new(0));
        let counted = starts.clone();

        let handle = supervise("test task", move || {
            let starts = counted.clone();
            async move {
                if starts.fetch_add(1, Ordering::SeqCst) < 2 {
                    panic!("transient failure");
                }
            }
        });

        handle.await.unwrap();
        check!(starts.load(Ordering::SeqCst) == 3);
    }

    #[tokio::test(start_paused = true)]
    async fn aborting_the_supervisor_stops_the_task() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let counted = ticks.clone();

        let handle = supervise("test task", move || {
            let ticks = counted.clone();
            async move {
                loop {
                    ticks.fetch_add(1, Ordering::SeqCst);
                    sleep(Duration::from_secs(1)).await;
                }
            }
        });

        sleep(Duration::from_millis(2500)).await;
        handle.abort();
        let _ = handle.await;
        let stopped_at = ticks.load(Ordering::SeqCst);

        sleep(Duration::from_secs(10)).await;
        check!(ticks.load(Ordering::SeqCst) == stopped_at);
    }
}
