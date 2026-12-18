//! Agent browsing sessions: an AI assistant looking at the site signed in, as
//! staff or as an ordinary member.
//!
//! Orrery creates two agent accounts, one with staff privileges and one
//! without, and the user sync marks them here
//! ([UserInfo::is_agent](common::message::user::UserInfo::is_agent)). Neither
//! can be signed in to: the user service refuses them at every sign-in lane.
//! The staff MCP tool `open_browser_session` ([crate::mcp::browser_session])
//! opens a session for one through [open], and hands its cookie to the
//! assistant, which sets it in a headless browser.
//!
//! Everything that makes such a session safe follows from the account:
//!
//! - **It is read-only.** [ReadOnly] refuses any request of the session's that
//!   could change something, which is every request with an unsafe method but
//!   the few in [READ_ONLY_POSTS], which only look. A handler that changes
//!   something on a safe method refuses an agent itself ([refused]), or
//!   leaves the change out for one.
//! - **It leaves no analytics behind.** [ReadOnly] serves each of the
//!   session's requests inside [common::agent::serve], and every sender of
//!   analytics records nothing there.
//! - **It ends.** It is opened with a [not_after](crate::session::not_after)
//!   entry, [LIFETIME] away, which no use of the session extends.
//!
//! The user service leaves the accounts out of search, mailing lists,
//! Constant Contact, email and statistics, by the same mark.

use std::collections::BTreeMap;

use anyhow::{Error, anyhow, ensure};
use common::{
    message::user::{
        AgentView, BasicInfo, Session as StoredSession, UserEmailInfo, UserEmailInfoRequest,
        UserInfo,
    },
    service::{request, request_typed},
};
use jiff::{SignedDuration, Timestamp};
use poem::{
    Endpoint, IntoResponse, Middleware, Request, Response, Route,
    endpoint::make_sync,
    http::{Method, StatusCode},
    post,
};
use sqlx::types::JsonValue;
use ulid::Ulid;

use crate::{
    middleware::{authorization::Authenticated, session_cookie::SESSION_COOKIE},
    session::not_after,
};

/// How long an agent browsing session lasts from when it is opened.
pub const LIFETIME: SignedDuration = SignedDuration::from_hours(4);

/// The requests with an unsafe method that an agent session may make anyway,
/// because they change nothing: a form asking what is wrong with it.
pub const READ_ONLY_POSTS: [&str; 4] = [
    crate::event::form::ADD_CHECK_PATH,
    crate::event::form::EDIT_CHECK_PATH,
    crate::project::form::ADD_CHECK_PATH,
    crate::project::form::EDIT_CHECK_PATH,
];

/// An agent browsing session, just opened.
#[derive(Debug)]
pub struct Opened {
    /// The session cookie's value.
    pub session_id: String,
    /// The account the session is signed in to.
    pub account: BasicInfo,
    /// The account's username, as orrery names accounts: its primary email
    /// address, which is where the user sync keeps orrery's username.
    pub username: String,
    /// When the session ends.
    pub expires: Timestamp,
}

impl Opened {
    /// The name of the cookie that carries the session.
    pub fn cookie_name(&self) -> &'static str {
        SESSION_COOKIE
    }
}

/// Open a session signed in to the agent account for `view`.
pub async fn open(view: AgentView) -> Result<Opened, Error> {
    let account = request::<Option<BasicInfo>>("user.basic_info.agent", view)
        .await?
        .ok_or_else(|| {
            anyhow!(
                "There is no {} agent account yet. Orrery creates the agent \
                 accounts, and the user sync brings them here.",
                view.name()
            )
        })?;

    // The user service chose the account by these marks; a session for any
    // other would not be what the caller asked for, nor safe.
    ensure!(
        account.is_agent(),
        "The account found is not an agent account"
    );
    ensure!(
        account.is_staff() == view.is_staff(),
        "The agent account found is not the {} one",
        view.name()
    );

    let username = request::<UserEmailInfo>(
        "user.info.email_info",
        UserEmailInfoRequest {
            user_id: account.user_id,
        },
    )
    .await?
    .primary_email;

    let session_id = crate::oauth2::types::random_token();
    let expires = Timestamp::now() + LIFETIME;

    let entries = BTreeMap::from([
        ("basic_info".to_string(), serde_json::to_value(&account)?),
        (
            "subject".to_string(),
            JsonValue::String(Ulid::new().to_string()),
        ),
        not_after::entry(expires),
    ]);

    // Stored before the cookie is handed over, and confirmed, so that the
    // first request to present it finds the session there.
    let session = StoredSession::new(&session_id, expires.to_string(), &entries)?;
    request_typed::<()>("user.session.save", session).await?;

    Ok(Opened {
        session_id,
        account,
        username,
        expires,
    })
}

/// The refusal of a request an agent session may not make.
pub fn refusal() -> poem::Error {
    poem::Error::from_string(
        "This is an agent browsing session, which is read-only: it can look at \
         any page it may see, but cannot change anything.",
        StatusCode::FORBIDDEN,
    )
}

/// The response refusing the request, if `user` is an agent account: for a
/// handler that changes something although its method is safe.
pub fn refused(user: &impl UserInfo) -> Option<Response> {
    user.is_agent().then(|| refusal().into_response())
}

/// Makes an agent session read-only and leaves no analytics of it behind;
/// see the [module documentation](self). Applied inside the authentication
/// middleware, whose [Authenticated] says whose session it is.
pub struct ReadOnly;

pub struct ReadOnlyEndpoint<E> {
    wrapped: E,
    /// [READ_ONLY_POSTS], routed: a request it finds a route for is one of
    /// them. Matched by the router the routes themselves are, so a pattern
    /// such as `:slug` means the same here as there.
    read_only_posts: Route,
}

impl<E: Endpoint> Middleware<E> for ReadOnly {
    type Output = ReadOnlyEndpoint<E>;

    fn transform(&self, ep: E) -> Self::Output {
        let read_only_posts = READ_ONLY_POSTS
            .into_iter()
            .fold(Route::new(), |route, path| {
                route.at(path, post(make_sync(|_| ())))
            });

        ReadOnlyEndpoint {
            wrapped: ep,
            read_only_posts,
        }
    }
}

impl<E> ReadOnlyEndpoint<E> {
    /// Whether a request with this method and address changes nothing.
    async fn changes_nothing(&self, method: &Method, uri: &poem::http::Uri) -> bool {
        if method.is_safe() {
            return true;
        }

        let probe = Request::builder()
            .method(method.clone())
            .uri(uri.clone())
            .finish();

        self.read_only_posts.call(probe).await.is_ok()
    }
}

impl<E: Endpoint> Endpoint for ReadOnlyEndpoint<E> {
    type Output = Response;

    async fn call(&self, req: Request) -> poem::Result<Self::Output> {
        let agent = req
            .extensions()
            .get::<Authenticated>()
            .is_some_and(|user| user.is_agent());

        if !agent {
            return Ok(self.wrapped.call(req).await?.into_response());
        }

        if !self.changes_nothing(req.method(), req.uri()).await {
            return Err(refusal());
        }

        Ok(common::agent::serve(self.wrapped.call(req))
            .await?
            .into_response())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use assert2::check;
    use poem::{EndpointExt, get, handler, test::TestClient};

    use super::*;

    fn account(is_agent: bool) -> Authenticated {
        Authenticated(Some(Arc::new(BasicInfo {
            user_id: Ulid::nil(),
            handle: "someone".to_string(),
            is_staff: true,
            is_superuser: true,
            public: true,
            protected: false,
            needs_point: false,
            is_agent,
        })))
    }

    /// Answers whether it was reached as work for an agent's request.
    #[handler]
    fn serving() -> String {
        common::agent::is_serving().to_string()
    }

    fn site(user: Authenticated) -> TestClient<impl Endpoint> {
        let routes = Route::new()
            .at(
                "/projects/:slug",
                get(serving).post(serving).delete(serving),
            )
            .at(crate::project::form::EDIT_CHECK_PATH, post(serving))
            .at(crate::project::form::ADD_CHECK_PATH, post(serving))
            .at("/add/project", post(serving));

        TestClient::new(routes.with(ReadOnly).data(user))
    }

    #[tokio::test]
    async fn an_agent_looks_without_being_recorded() {
        let response = site(account(true)).get("/projects/frogwatch").send().await;

        response.assert_status_is_ok();
        response.assert_text("true").await;
    }

    #[tokio::test]
    async fn an_agent_changes_nothing() {
        let client = site(account(true));

        client
            .post("/projects/frogwatch")
            .send()
            .await
            .assert_status(StatusCode::FORBIDDEN);
        client
            .delete("/projects/frogwatch")
            .send()
            .await
            .assert_status(StatusCode::FORBIDDEN);
        client
            .post("/add/project")
            .send()
            .await
            .assert_status(StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn an_agent_may_ask_a_form_what_is_wrong_with_it() {
        let client = site(account(true));

        let edit = client.post("/projects/frogwatch/edit/check").send().await;
        edit.assert_status_is_ok();
        edit.assert_text("true").await;

        client
            .post("/add/project/check")
            .send()
            .await
            .assert_status_is_ok();
    }

    #[tokio::test]
    async fn anybody_else_is_untouched() {
        for user in [account(false), Authenticated(None)] {
            let client = site(user);

            let response = client.post("/projects/frogwatch").send().await;
            response.assert_status_is_ok();
            response.assert_text("false").await;
        }
    }

    #[test]
    fn a_handler_that_writes_on_a_safe_method_refuses_an_agent() {
        let refusal = refused(&account(true)).expect("an agent is refused");

        check!(refusal.status() == StatusCode::FORBIDDEN);
        check!(refused(&account(false)).is_none());
        check!(refused(&Authenticated(None)).is_none());
    }
}
