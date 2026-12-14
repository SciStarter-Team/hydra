//! A page whose making takes longer than a proxy between here and the
//! browser waits on a silent connection: the answer starts at once, a space
//! every few seconds keeps it alive, and the page follows when it is ready.
//! Leading whitespace is harmless in HTML. The same as orrery's
//! `streaming_response`.

use std::{future::Future, io, time::Duration};

use futures::{Stream, StreamExt, stream};
use poem::{Body, Response};
use tokio::{task::JoinHandle, time::Interval};

/// How often a space is sent while the page is made.
const EVERY: Duration = Duration::from_secs(5);

/// An HTML response whose page is what `page` makes.
pub fn html(page: impl Future<Output = String> + Send + 'static) -> Response {
    Response::builder()
        .content_type("text/html; charset=utf-8")
        .body(Body::from_bytes_stream(spaced(page, EVERY)))
}

/// What is sent while `page` is made: a space each `every`, then the page.
/// The page is made apart from the response, so a reader who leaves doesn't
/// cut it short.
fn spaced(
    page: impl Future<Output = String> + Send + 'static,
    every: Duration,
) -> impl Stream<Item = io::Result<Vec<u8>>> {
    let mut tick = tokio::time::interval(every);
    // The first tick is at once; the first space waits a whole interval.
    tick.reset();

    stream::unfold(
        Some((tokio::spawn(page), tick)),
        |state: Option<(JoinHandle<String>, Interval)>| async move {
            let (mut making, mut tick) = state?;
            tokio::select! {
                made = &mut making => Some((
                    made.map(String::into_bytes).map_err(io::Error::other),
                    None,
                )),
                _ = tick.tick() => Some((Ok(b" ".to_vec()), Some((making, tick)))),
            }
        },
    )
    .boxed()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn spaces_are_sent_until_the_page_is_ready() {
        let sent: Vec<Vec<u8>> = spaced(
            async {
                tokio::time::sleep(Duration::from_secs(12)).await;
                String::from("<p>done</p>")
            },
            Duration::from_secs(5),
        )
        .map(Result::unwrap)
        .collect()
        .await;

        check!(sent == [b" ".to_vec(), b" ".to_vec(), b"<p>done</p>".to_vec()]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_ready_at_once_is_sent_alone() {
        let sent: Vec<Vec<u8>> = spaced(async { String::from("ok") }, Duration::from_secs(5))
            .map(Result::unwrap)
            .collect()
            .await;

        check!(sent == [b"ok".to_vec()]);
    }
}
