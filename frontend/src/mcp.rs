//! Lightweight MCP (Model Context Protocol) implementation for SciStarter.
//!
//! This module provides read-only access to SciStarter data for AI agents.
//! It is served over HTTP as the protocol's Streamable HTTP transport.
//!
//! The server in this file ([`public_endpoint`], mounted at `/-mcp`) is
//! public and read-only. The [`content`] submodule provides a separate,
//! token-authenticated endpoint for staff, serving both its own content
//! editing tools, the email tools in [`email`], and the database query
//! tools in [`query`]. Both are served through [`server`], which adapts the
//! official SDK's transport to poem.

pub mod browser_session;
pub mod content;
pub mod editor_pages;
pub mod email;
pub mod golinks;
pub mod query;
pub(crate) mod server;

use anyhow::Error;
use common::shared::db;
use poem::Endpoint;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
};
use serde_json::{Value, json};
use ulid::Ulid;

use crate::choice::{ChoiceList, ChoiceValue};
use crate::project::{ProjectStatus, push_listing_rule};

/// Base URL for SciStarter
const SCISTARTER_BASE_URL: &str = "https://scistarter.org";

/// Server information
const SERVER_NAME: &str = "SciStarter MCP";
pub(crate) const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Tool definitions for MCP
pub(crate) fn tool_definitions() -> Vec<Value> {
    let Value::Array(tools) = json!([
        {
            "name": "search_projects",
            "description": "Search for citizen science projects by keyword. Returns matching projects with basic info.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query (keywords to match against project names and descriptions)"
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of results to return (default: 10, max: 50)",
                        "default": 10
                    }
                },
                "required": ["query"]
            }
        },
        {
            "name": "get_project",
            "description": "Get detailed information about a specific citizen science project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_id": {
                        "type": "string",
                        "description": "The project's ULID identifier"
                    }
                },
                "required": ["project_id"]
            }
        },
        {
            "name": "search_events",
            "description": "Search for citizen science events by keyword.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Search query (keywords to match against event names)"
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of results to return (default: 10, max: 50)",
                        "default": 10
                    }
                },
                "required": ["query"]
            }
        },
        {
            "name": "get_event",
            "description": "Get detailed information about a specific citizen science event. Each of its instances (dates) has a begin and an end; the end is null when none was given.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "event_id": {
                        "type": "string",
                        "description": "The event's ULID identifier"
                    }
                },
                "required": ["event_id"]
            }
        },
        {
            "name": "list_topics",
            "description": "List all available project topics/categories.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        },
        {
            "name": "list_activities",
            "description": "List all available project activity types.",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }
    ]) else {
        unreachable!("the tool list is an array literal")
    };

    tools
}

/// The public, read-only MCP server.
struct PublicServer;

impl ServerHandler for PublicServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, SERVER_VERSION))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(server::tools_from_json(
            tool_definitions(),
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = server::arguments(request.arguments);

        let result = match request.name.as_ref() {
            "search_projects" => tool_search_projects(arguments).await,
            "get_project" => tool_get_project(arguments).await,
            "search_events" => tool_search_events(arguments).await,
            "get_event" => tool_get_event(arguments).await,
            "list_topics" => tool_list_topics().await,
            "list_activities" => tool_list_activities().await,
            name => Err(anyhow::anyhow!("Unknown tool: {name}")),
        };

        Ok(server::text_result(result).into())
    }
}

/// The public MCP endpoint, mounted at `/-mcp`.
pub fn public_endpoint() -> impl Endpoint {
    server::endpoint(|| PublicServer)
}

// Tool implementations

/// A project as `search_projects` lists it.
#[derive(sqlx::FromRow)]
struct ProjectSearchRow {
    project_id: String,
    name: String,
    description: String,
    status: String,
    slug: String,
}

async fn tool_search_projects(args: Value) -> Result<String, Error> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: query"))?;

    let limit = args
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(10)
        .min(50) as i32;

    if query.trim().is_empty() {
        return Ok("[]".to_string());
    }

    let search_term = crate::search::fts5_prefix_query(query);

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT p.project_id, p.name, p.description, p.status, ent.slug \
         FROM projects_fts f \
         JOIN projects p ON f.project_id = p.project_id \
         JOIN entities ent ON ent.target = p.project_id AND ent.kind = 'Project' \
         WHERE f.name MATCH ",
    );
    qb.push_bind(search_term);
    qb.push(" AND ent.publish = 1");
    push_listing_rule(&mut qb, &ProjectStatus::LISTED_WHEN_INACTIVE);
    qb.push(" ORDER BY rank LIMIT ");
    qb.push_bind(limit);

    let rows = qb
        .build_query_as::<ProjectSearchRow>()
        .fetch_all(db())
        .await?;

    let results: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            json!({
                "project_id": row.project_id,
                "name": row.name,
                "description": truncate_string(&row.description, 200),
                "status": row.status,
                "url": format!("{}/{}", SCISTARTER_BASE_URL, row.slug)
            })
        })
        .collect();

    Ok(serde_json::to_string_pretty(&results)?)
}

/// A project as `get_project` describes it.
#[derive(sqlx::FromRow)]
struct ProjectRow {
    project_id: String,
    name: String,
    description: String,
    status: String,
    goal: String,
    task: String,
    difficulty: String,
    time_required: String,
    location_type: String,
    city: String,
    state: String,
    country: String,
    begin: Option<String>,
    end: Option<String>,
    image: String,
    slug: String,
}

async fn tool_get_project(args: Value) -> Result<String, Error> {
    let project_id_str = args
        .get("project_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: project_id"))?;

    let _project_id: Ulid = project_id_str
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid project_id format"))?;

    let mut qb = sqlx::QueryBuilder::new(
        "SELECT p.project_id, p.name, p.description, p.status, p.goal, p.task, \
                p.difficulty, p.time_required, p.location_type, p.city, p.state, p.country, \
                p.begin, p.end, p.image, ent.slug \
         FROM projects p \
         JOIN entities ent ON ent.target = p.project_id AND ent.kind = 'Project' \
         WHERE p.project_id = ",
    );
    qb.push_bind(project_id_str);
    qb.push(" AND ent.publish = 1");
    push_listing_rule(&mut qb, &ProjectStatus::LISTED_WHEN_INACTIVE);

    let row = qb
        .build_query_as::<ProjectRow>()
        .fetch_optional(db())
        .await?;

    let Some(row) = row else {
        return Err(anyhow::anyhow!("Project not found or not available"));
    };

    let topics = ChoiceValue::names_of_target(ChoiceList::Topic, project_id_str).await?;
    let activities = ChoiceValue::names_of_target(ChoiceList::Activity, project_id_str).await?;

    let result = json!({
        "project_id": row.project_id,
        "name": row.name,
        "url": format!("{}/{}", SCISTARTER_BASE_URL, row.slug),
        "description": row.description,
        "goal": row.goal,
        "task": row.task,
        "status": row.status,
        "image": row.image,
        "difficulty": row.difficulty,
        "time_required": row.time_required,
        "location_type": row.location_type,
        "city": row.city,
        "state": row.state,
        "country": row.country,
        "begin": row.begin,
        "end": row.end,
        "topics": topics,
        "activities": activities
    });

    Ok(serde_json::to_string_pretty(&result)?)
}

async fn tool_search_events(args: Value) -> Result<String, Error> {
    let query = args
        .get("query")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: query"))?;

    let limit = args
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(10)
        .min(50) as i32;

    if query.trim().is_empty() {
        return Ok("[]".to_string());
    }

    let search_term = crate::search::fts5_prefix_query(query);

    let rows = sqlx::query!(
        r#"
        SELECT e.event_id, e.name, e.description, e.status, ent.slug
        FROM events_fts f
        JOIN events e ON f.event_id = e.event_id
        JOIN entities ent ON ent.target = e.event_id AND ent.kind = 'Event'
        WHERE f.name MATCH ?
        AND ent.publish = 1
        ORDER BY rank
        LIMIT ?
        "#,
        search_term,
        limit
    )
    .fetch_all(db())
    .await?;

    let results: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            json!({
                "event_id": row.event_id,
                "name": row.name,
                "description": truncate_string(&row.description, 200),
                "status": row.status,
                "url": format!("{}/{}", SCISTARTER_BASE_URL, row.slug)
            })
        })
        .collect();

    Ok(serde_json::to_string_pretty(&results)?)
}

async fn tool_get_event(args: Value) -> Result<String, Error> {
    let event_id_str = args
        .get("event_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("Missing required parameter: event_id"))?;

    let _event_id: Ulid = event_id_str
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid event_id format"))?;

    let row = sqlx::query!(
        r#"
        SELECT e.event_id, e.name, e.description, e.status, e.image,
               e.city, e.state, e.country, ent.slug
        FROM events e
        JOIN entities ent ON ent.target = e.event_id AND ent.kind = 'Event'
        WHERE e.event_id = ?
        AND ent.publish = 1
        "#,
        event_id_str
    )
    .fetch_optional(db())
    .await?;

    let Some(row) = row else {
        return Err(anyhow::anyhow!("Event not found or not published"));
    };

    // Get event instances (timing)
    let instances = sqlx::query!(
        "SELECT begin, end FROM event_instances WHERE event_id = ? ORDER BY begin",
        event_id_str
    )
    .fetch_all(db())
    .await?;

    let instances_json: Vec<Value> = instances
        .into_iter()
        // An instance stored as ending when it begins was given no end.
        .map(|i| {
            let end = (i.end != i.begin).then_some(i.end);
            json!({"begin": i.begin, "end": end})
        })
        .collect();

    let result = json!({
        "event_id": row.event_id,
        "name": row.name,
        "url": format!("{}/{}", SCISTARTER_BASE_URL, row.slug),
        "description": row.description,
        "status": row.status,
        "image": row.image,
        "city": row.city,
        "state": row.state,
        "country": row.country,
        "instances": instances_json
    });

    Ok(serde_json::to_string_pretty(&result)?)
}

/// The names of the values of the list, in list order.
async fn list_names(list: ChoiceList) -> Result<String, Error> {
    let names: Vec<String> = ChoiceValue::all(list)
        .await?
        .into_iter()
        .map(|value| value.name)
        .collect();

    Ok(serde_json::to_string_pretty(&names)?)
}

async fn tool_list_topics() -> Result<String, Error> {
    list_names(ChoiceList::Topic).await
}

async fn tool_list_activities() -> Result<String, Error> {
    list_names(ChoiceList::Activity).await
}

/// Truncate a string to a maximum length, adding "..." if truncated
fn truncate_string(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        format!("{}...", &s[..max_len.saturating_sub(3)])
    }
}
