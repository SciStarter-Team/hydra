//! Serving an MCP server over HTTP, shared by every MCP endpoint the site
//! offers.
//!
//! The protocol itself (Streamable HTTP, JSON-RPC, version negotiation) is
//! the official SDK's, [`rmcp`]; this module only adapts it to poem and
//! fixes the choices every endpoint here makes the same way:
//!
//! - **Stateless.** Several frontend instances answer behind one address,
//!   and nothing routes a client back to the one it began with, so no
//!   instance may keep a session another would need. Each request stands
//!   alone, and its response is plain JSON.
//! - **Host checked.** Only requests addressed to the site's own domain are
//!   served, so a page elsewhere cannot reach a server through DNS rebinding.
//!
//! Authentication is not done here: an endpoint that needs it wraps the
//! endpoint this returns in a middleware that refuses a request before it
//! arrives, and leaves who the caller is in the request's extensions, where a
//! tool reads it back with [`caller`].

use std::sync::Arc;

use anyhow::Error;
use poem::{Endpoint, endpoint::TowerCompatExt};
use rmcp::{
    RoleServer, ServerHandler,
    model::{CallToolResult, ContentBlock, JsonObject, Tool},
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use serde_json::Value;

/// The largest request an endpoint accepts. A page's HTML travels in one
/// request, and the longest pages are some tens of kilobytes; this leaves
/// room for several times that and no more.
const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024;

/// An endpoint serving the MCP server `make` builds, one for each request.
pub(crate) fn endpoint<S>(make: impl Fn() -> S + Send + Sync + 'static) -> impl Endpoint
where
    S: ServerHandler + Send + 'static,
{
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        .with_max_request_body_bytes(MAX_REQUEST_BYTES)
        .with_allowed_hosts(allowed_hosts());

    StreamableHttpService::new(
        move || Ok(make()),
        Arc::new(NeverSessionManager::default()),
        config,
    )
    .compat()
}

/// The hosts a request may be addressed to: the site's own domain, and in a
/// debug build the loopback addresses it is reached at while developing.
fn allowed_hosts() -> Vec<String> {
    let mut hosts = vec![env!("DOMAIN").to_string()];

    if cfg!(debug_assertions) {
        hosts.extend(["localhost", "127.0.0.1", "::1"].map(String::from));
    }

    hosts
}

/// Who is calling, as the endpoint's authentication middleware recorded it
/// in the request's extensions; `None` if it recorded nothing of type `T`.
pub(crate) fn caller<T>(context: &RequestContext<RoleServer>) -> Option<T>
where
    T: Clone + Send + Sync + 'static,
{
    context
        .extensions
        .get::<poem::http::request::Parts>()?
        .extensions
        .get::<T>()
        .cloned()
}

/// Tools described as JSON (`name`, `description`, `inputSchema`), as the
/// protocol's [`Tool`]s.
pub(crate) fn tools_from_json(definitions: impl IntoIterator<Item = Value>) -> Vec<Tool> {
    definitions
        .into_iter()
        .map(|definition| {
            serde_json::from_value(definition).expect("a tool definition is a valid MCP tool")
        })
        .collect()
}

/// A tool call's arguments, as one JSON object (empty when none were given).
pub(crate) fn arguments(arguments: Option<JsonObject>) -> Value {
    Value::Object(arguments.unwrap_or_default())
}

/// A tool's textual outcome as the result of the call. A failure is reported
/// as a tool error, whose message the assistant reads and can act on, rather
/// than as a protocol error, which clients show only as "the tool failed".
pub(crate) fn text_result(result: Result<String, Error>) -> CallToolResult {
    match result {
        Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
        Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("{e:#}"))]),
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use serde_json::json;

    use super::*;

    /// The JSON tool definitions the endpoints keep become protocol tools
    /// with their names, descriptions and schemas intact.
    #[test]
    fn json_definitions_become_tools() {
        let tools = tools_from_json([json!({
            "name": "list_things",
            "description": "Lists the things.",
            "inputSchema": { "type": "object", "properties": {} }
        })]);

        check!(tools.len() == 1);
        check!(tools[0].name == "list_things");
        check!(tools[0].description.as_deref() == Some("Lists the things."));
        check!(tools[0].input_schema.get("type") == Some(&json!("object")));
    }

    /// A failing tool's message reaches the assistant as a tool error.
    #[test]
    fn failures_are_tool_errors() {
        let result = text_result(Err(anyhow::anyhow!("no such page")));

        check!(result.is_error == Some(true));
        check!(
            serde_json::to_string(&result)
                .unwrap()
                .contains("no such page")
        );
    }

    /// Who an authentication middleware said was calling.
    #[derive(Clone)]
    struct Who(&'static str);

    /// A server with one tool, `whoami`, that answers with [`caller`].
    struct Echo;

    impl ServerHandler for Echo {
        fn get_info(&self) -> rmcp::model::ServerConfig {
            rmcp::model::ServerConfig::new(
                rmcp::model::ServerCapabilities::builder()
                    .enable_tools()
                    .build(),
            )
        }

        async fn call_tool(
            &self,
            _request: rmcp::model::CallToolRequestParams,
            context: RequestContext<RoleServer>,
        ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
            let who = caller::<Who>(&context).map(|who| who.0.to_string());
            Ok(text_result(who.ok_or_else(|| anyhow::anyhow!("nobody"))).into())
        }
    }

    fn client() -> poem::test::TestClient<impl Endpoint> {
        use poem::EndpointExt;

        poem::test::TestClient::new(endpoint(|| Echo).data(Who("an editor")))
    }

    /// POST `message` as a client speaking `version` would.
    async fn post(
        client: &poem::test::TestClient<impl Endpoint>,
        message: Value,
        version: Option<&str>,
    ) -> poem::test::TestResponse {
        let mut request = client
            .post("/")
            .header("host", env!("DOMAIN"))
            .header("accept", "application/json, text/event-stream")
            .content_type("application/json")
            .body(message.to_string());

        if let Some(version) = version {
            request = request.header("mcp-protocol-version", version);
        }

        request.send().await
    }

    /// A client of an earlier protocol version gets through the handshake
    /// and calls a tool, statelessly, and the tool learns who the endpoint's
    /// middleware said was calling.
    #[tokio::test]
    async fn a_client_initializes_and_calls_a_tool() {
        let client = client();

        let response = post(
            &client,
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "test", "version": "1" }
                }
            }),
            None,
        )
        .await;
        response.assert_status_is_ok();
        let body: Value = response.json().await.value().deserialize();
        check!(body["result"]["protocolVersion"] == "2025-06-18");
        check!(succeeded(&body));

        let response = post(
            &client,
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            Some("2025-06-18"),
        )
        .await;
        response.assert_status(poem::http::StatusCode::ACCEPTED);

        let response = post(
            &client,
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": { "name": "whoami", "arguments": {} }
            }),
            Some("2025-06-18"),
        )
        .await;
        response.assert_status_is_ok();
        let body: Value = response.json().await.value().deserialize();
        check!(body["result"]["content"][0]["text"] == "an editor");
    }

    fn succeeded(body: &Value) -> bool {
        body.get("error").is_none()
    }

    /// A request addressed to another host is refused.
    #[tokio::test]
    async fn other_hosts_are_refused() {
        let response = client()
            .post("/")
            .header("host", "attacker.example")
            .header("accept", "application/json, text/event-stream")
            .content_type("application/json")
            .body(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }).to_string())
            .send()
            .await;

        check!(response.0.status().is_client_error());
    }
}
