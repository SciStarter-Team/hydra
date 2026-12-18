//! `open_browser_session`, the content MCP endpoint's tool for opening an
//! agent browsing session ([crate::agent]).
//!
//! The tool hands back a session cookie for the assistant to set in a headless
//! browser, signed in to the staff agent account or the member one. Orrery's
//! tool of the same name does the same for orrery; the result has the same
//! shape, but each site's cookie is its own, since each signs its own sessions
//! in.

use anyhow::{Error, anyhow};
use common::message::user::AgentView;
use serde_json::{Value, json};

use crate::{agent, mcp_token::McpToken};

pub fn tool_definitions() -> Vec<Value> {
    let views: Vec<&str> = AgentView::ALL.into_iter().map(AgentView::name).collect();

    vec![json!({
        "name": "open_browser_session",
        "description": format!(
            "Open a read-only browsing session on {domain}, signed in to an agent account: \
             'staff' sees the site as staff do, 'member' as an ordinary signed-in member. \
             Returns the site's url and the session cookie, to set in a headless browser \
             before visiting the site. The cookie is host-only, as its name's __Host- prefix \
             requires, so set it for the url rather than a domain (CDP Network.setCookie \
             takes 'url'); 'expires' is RFC 3339. \
             The session can look at any page its account may see, but every request that \
             could change something is refused, and nothing it does is counted in the \
             site's analytics. It ends {hours} hours after it is opened.",
            domain = env!("DOMAIN"),
            hours = agent::LIFETIME.as_hours(),
        ),
        "inputSchema": {
            "type": "object",
            "properties": {
                "view": {
                    "type": "string",
                    "enum": views,
                    "description": "Which agent account to sign in as"
                }
            },
            "required": ["view"]
        }
    })]
}

pub async fn dispatch(
    name: &str,
    arguments: &Value,
    caller: Option<&McpToken>,
) -> Option<Result<String, Error>> {
    match name {
        "open_browser_session" => Some(open_browser_session(arguments, caller).await),
        _ => None,
    }
}

async fn open_browser_session(
    arguments: &Value,
    caller: Option<&McpToken>,
) -> Result<String, Error> {
    let view = arguments
        .get("view")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("Missing required parameter: view"))?;
    let view = AgentView::from_name(view)
        .ok_or_else(|| anyhow!("Unknown view '{view}': it is either 'staff' or 'member'"))?;

    let opened = agent::open(view).await?;

    // Not an analytics record, which an agent leaves none of: who opened a
    // session signed in to an account with staff privileges, for the server's
    // own log.
    tracing::warn!(
        view = view.name(),
        account = %opened.account.user_id,
        token = caller.map(|token| token.name.as_str()).unwrap_or("unknown"),
        expires = %opened.expires,
        "Agent browsing session opened"
    );

    Ok(serde_json::to_string_pretty(&describe(view, &opened))?)
}

/// The tool's result for an opened session, in the shape orrery's tool of the
/// same name gives, so that one browsing script serves both sites. The cookie
/// names no domain: it is host-only, as its `__Host-` prefix requires, and is
/// set for `url`.
fn describe(view: AgentView, opened: &agent::Opened) -> Value {
    json!({
        "url": format!("https://{}/", env!("DOMAIN")),
        "cookie": {
            "name": opened.cookie_name(),
            "value": opened.session_id,
            "path": "/",
            "secure": true,
            "httpOnly": true,
            "sameSite": "Lax",
            "expires": opened.expires.to_string(),
        },
        "account": opened.username,
        "staff": view.is_staff(),
        "read_only": true,
    })
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use common::message::user::BasicInfo;
    use ulid::Ulid;

    use super::*;

    #[test]
    fn the_result_carries_the_contract_orrery_shares() {
        let opened = agent::Opened {
            session_id: "secret".to_string(),
            account: BasicInfo {
                user_id: Ulid::nil(),
                handle: "staff-agent".to_string(),
                is_staff: true,
                is_superuser: true,
                public: false,
                protected: false,
                needs_point: false,
                is_agent: true,
            },
            username: "staff-agent@scistarter.invalid".to_string(),
            expires: "2026-12-18T20:00:00Z".parse().unwrap(),
        };

        let result = describe(AgentView::Staff, &opened);

        check!(result["url"] == json!(format!("https://{}/", env!("DOMAIN"))));
        check!(result["cookie"]["value"] == json!("secret"));
        check!(result["cookie"]["path"] == json!("/"));
        check!(result["cookie"]["httpOnly"] == json!(true));
        check!(result["cookie"]["expires"] == json!("2026-12-18T20:00:00Z"));
        check!(result["cookie"].get("domain") == None);
        check!(result["account"] == json!("staff-agent@scistarter.invalid"));
        check!(result["staff"] == json!(true));
        check!(result["read_only"] == json!(true));
    }

    #[test]
    fn the_tool_offers_both_views() {
        let tools = tool_definitions();

        check!(tools[0]["name"] == json!("open_browser_session"));
        check!(tools[0]["inputSchema"]["properties"]["view"]["enum"] == json!(["staff", "member"]));
    }
}
