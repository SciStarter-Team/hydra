//! Work done for an agent account's request.
//!
//! An agent account is one an AI assistant browses the site as, through a
//! session opened by the staff MCP tool `open_browser_session` (see
//! [crate::message::user::UserInfo::is_agent]). Its requests leave no
//! analytics behind: the frontend serves each of them inside [serve], and
//! every sender of analytics checks [is_serving] and records nothing while
//! it holds. The rule is explicit and lives with the senders, so that no
//! analytics call site has to know whose request it is serving.

use std::future::Future;

use tokio::task::JoinHandle;

tokio::task_local! {
    static SERVING: ();
}

/// Do `work` for an agent's request.
pub async fn serve<F: Future>(work: F) -> F::Output {
    SERVING.scope((), work).await
}

/// Whether the current task is doing work for an agent's request.
pub fn is_serving() -> bool {
    SERVING.try_with(|_| ()).is_ok()
}

/// [tokio::spawn], carrying an agent's request into the spawned task, which
/// would otherwise not know whose request it serves.
pub fn spawn<F>(work: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    if is_serving() {
        tokio::spawn(serve(work))
    } else {
        tokio::spawn(work)
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[tokio::test]
    async fn only_work_done_for_an_agent_is_serving_one() {
        check!(!is_serving());
        check!(serve(async { is_serving() }).await);
        check!(!is_serving());
    }

    #[tokio::test]
    async fn spawned_work_keeps_the_request_it_was_spawned_for() {
        check!(serve(async { spawn(async { is_serving() }).await.unwrap() }).await);
        check!(!spawn(async { is_serving() }).await.unwrap());
        check!(!serve(async { tokio::spawn(async { is_serving() }).await.unwrap() }).await);
    }
}
