//! Token-authenticated MCP endpoint for viewing and editing site
//! content.
//!
//! Mounted at `/-content-mcp`, this endpoint requires a bearer token
//! issued from the admin Engine Room (see [`crate::mcp_token`]). It
//! exposes tools for reading and writing the same content that staff
//! manage through the admin interface:
//!
//! - **Page content** (`list_content` / `get_content` / `create_content`
//!   / `update_content`) covering five `content_type`s:
//!   - `raw_html_page` — a [`PageContent`] of kind `RawHtml` (served bare,
//!     paired with a `RawHtml` entity)
//!   - `dressed_html_page` — a [`PageContent`] of kind `DressedHtml` (served
//!     inside the site's standard dressing, paired with a `DressedHtml` entity)
//!   - `simple_page` — a [`PageContent`] of kind `Wysiwyg` (body is
//!     Quill Delta JSON)
//!   - `component_page` — a [`PageBuilderPage`]
//!   - `component` — a [`PageBuilderComponent`]
//! - **Entity records** (`list_entities` / `get_entity` /
//!   `create_entity` / `update_entity`) — the slug-to-target routing
//!   layer ([`Entity`]).
//! - **Editors' pages** (see [`super::editor_pages`]) — bringing page-builder
//!   pages into the content editors' pages.
//! - **Automatic email** (see [`super::email`]) — the stored emails the
//!   site sends without being asked, and the triggers that send them.
//! - **Go links** (see [`super::golinks`]) — the `/go/<slug>` short
//!   addresses.
//! - **Browsing** (see [`super::browser_session`]) — read-only sessions on
//!   the site, signed in to an agent account, for a headless browser.
//!
//! All writes go through the `LoadStorePeered::store()` path so changes
//! propagate to every frontend instance, exactly as the admin handlers
//! do.

use std::str::FromStr;

use anyhow::{Error, anyhow, bail};
use common::{message::log::PageChange, service::log_activity, shared::db};
use poem::{Endpoint, EndpointExt, IntoResponse, Request, Response, http::StatusCode};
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

use super::{SERVER_VERSION, server};

#[cfg(feature = "page-builder")]
mod builder;
use crate::entity::{Entity, EntityKind, EntityTarget};
use crate::mcp_token::McpToken;
use crate::page_change::entity_change;
use crate::pagecontent::{PageContent, PageContentKind};
use crate::peering::LoadStorePeered;

const SERVER_NAME: &str = "SciStarter Content MCP";

/// The content-management endpoint, mounted at `/-content-mcp`. Every
/// request must carry a valid `Authorization: Bearer <token>` header.
pub fn endpoint() -> impl Endpoint {
    server::endpoint(|| ContentServer).around(authenticate)
}

/// Refuse a request that does not carry a valid MCP bearer token, before
/// the protocol is spoken at all.
///
/// The token presented is left in the request's extensions, where a tool
/// reads it back with [server::caller] to say who called it.
async fn authenticate<E: Endpoint>(next: E, mut request: Request) -> poem::Result<Response> {
    let presented = request
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|auth| auth.strip_prefix("Bearer "))
        .map(str::to_string);

    if let Some(token) = presented {
        if let Ok(token) = McpToken::validate(&token).await {
            request.extensions_mut().insert(token);
            return Ok(next.call(request).await?.into_response());
        }
    }

    Ok(Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header("WWW-Authenticate", "Bearer")
        .content_type("application/json")
        .body(
            json!({
                "error": "Unauthorized: a valid MCP bearer token is required"
            })
            .to_string(),
        ))
}

/// The staff content-management MCP server.
struct ContentServer;

impl ServerHandler for ContentServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, SERVER_VERSION))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let Value::Array(tools) = get_tools() else {
            unreachable!("the tool list is an array")
        };

        Ok(ListToolsResult::with_all_items(server::tools_from_json(
            tools,
        )))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let arguments = server::arguments(request.arguments);
        let caller = server::caller::<McpToken>(&context);

        Ok(server::text_result(call(&request.name, arguments, caller.as_ref()).await).into())
    }
}

/// Run the tool called `name` for the holder of `caller`.
async fn call(name: &str, arguments: Value, caller: Option<&McpToken>) -> Result<String, Error> {
    match name {
        "list_content" => tool_list_content(arguments).await,
        "get_content" => tool_get_content(arguments).await,
        "create_content" => tool_create_content(arguments).await,
        "update_content" => tool_update_content(arguments).await,
        "patch_content" => tool_patch_content(arguments).await,
        "list_entities" => tool_list_entities(arguments).await,
        "get_entity" => tool_get_entity(arguments).await,
        "create_entity" => tool_create_entity(arguments).await,
        "update_entity" => tool_update_entity(arguments).await,
        other => {
            #[cfg(feature = "page-builder")]
            if let Some(result) = builder::dispatch(other, arguments.clone()).await {
                return result;
            }
            if let Some(result) = super::editor_pages::dispatch(other, arguments.clone()).await {
                return result;
            }
            if let Some(result) = super::email::dispatch(other, arguments.clone()).await {
                return result;
            }
            if let Some(result) = super::golinks::dispatch(other, arguments.clone()).await {
                return result;
            }
            if let Some(result) = super::browser_session::dispatch(other, &arguments, caller).await
            {
                return result;
            }
            match super::query::dispatch(other, arguments).await {
                Some(result) => result,
                None => Err(anyhow!("Unknown tool: {other}")),
            }
        }
    }
}

// ==================== Content type dispatch ====================

/// The kinds of editable page content this endpoint exposes.
#[derive(Clone, Copy)]
enum ContentType {
    /// A page kept as a [`PageContent`].
    Page(PagePart),
    /// Page-builder source: a component page or a component.
    #[cfg(feature = "page-builder")]
    Builder(builder::Source),
}

/// The pages kept as [`PageContent`].
#[derive(Clone, Copy)]
enum PagePart {
    RawHtml,
    DressedHtml,
    /// A Simple page, written in the Quill editor.
    #[cfg(feature = "page-builder")]
    Simple,
}

impl PagePart {
    fn kind(self) -> PageContentKind {
        match self {
            PagePart::RawHtml => PageContentKind::RawHtml,
            PagePart::DressedHtml => PageContentKind::DressedHtml,
            #[cfg(feature = "page-builder")]
            PagePart::Simple => PageContentKind::Wysiwyg,
        }
    }
}

impl ContentType {
    /// The names `content_type` may take.
    const NAMES: &[&str] = &[
        "raw_html_page",
        "dressed_html_page",
        #[cfg(feature = "page-builder")]
        "simple_page",
        #[cfg(feature = "page-builder")]
        "component_page",
        #[cfg(feature = "page-builder")]
        "component",
    ];

    fn parse(args: &Value) -> Result<Self, Error> {
        match required_str(args, "content_type")? {
            "raw_html_page" => Ok(Self::Page(PagePart::RawHtml)),
            "dressed_html_page" => Ok(Self::Page(PagePart::DressedHtml)),
            #[cfg(feature = "page-builder")]
            "simple_page" => Ok(Self::Page(PagePart::Simple)),
            #[cfg(feature = "page-builder")]
            "component_page" => Ok(Self::Builder(builder::Source::Page)),
            #[cfg(feature = "page-builder")]
            "component" => Ok(Self::Builder(builder::Source::Component)),
            other => Err(anyhow!(
                "Unknown content_type '{other}'. Expected one of: {}",
                Self::NAMES.join(", ")
            )),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Page(PagePart::RawHtml) => "raw_html_page",
            Self::Page(PagePart::DressedHtml) => "dressed_html_page",
            #[cfg(feature = "page-builder")]
            Self::Page(PagePart::Simple) => "simple_page",
            #[cfg(feature = "page-builder")]
            Self::Builder(source) => source.label(),
        }
    }

    /// A short description of how the `body` field is interpreted, for
    /// the benefit of the calling agent.
    fn body_format(self) -> &'static str {
        match self {
            Self::Page(PagePart::RawHtml) => "raw HTML",
            Self::Page(PagePart::DressedHtml) => {
                "raw HTML (rendered inside the site's standard dressing)"
            }
            #[cfg(feature = "page-builder")]
            Self::Page(PagePart::Simple) => "Quill Delta JSON",
            #[cfg(feature = "page-builder")]
            Self::Builder(_) => "page-builder template source",
        }
    }
}

// ==================== Content tools ====================

async fn tool_list_content(args: Value) -> Result<String, Error> {
    let content_type = ContentType::parse(&args)?;

    let items: Vec<Value> = match content_type {
        ContentType::Page(part) => {
            let kind = part.kind();
            let kind_str = kind.as_ref();
            let rows = sqlx::query!(
                r#"SELECT "pagecontent_id", "name" FROM "pagecontent"
                   WHERE "kind" = ? ORDER BY "pagecontent_id" DESC"#,
                kind_str
            )
            .fetch_all(db())
            .await?;

            rows.into_iter()
                .map(|row| json!({ "id": row.pagecontent_id, "name": row.name }))
                .collect()
        }
        #[cfg(feature = "page-builder")]
        ContentType::Builder(source) => builder::list(source).await?,
    };

    Ok(serde_json::to_string_pretty(&items)?)
}

async fn tool_get_content(args: Value) -> Result<String, Error> {
    let content_type = ContentType::parse(&args)?;
    let id = parse_ulid(&args, "id")?;

    let result = match content_type {
        ContentType::Page(part) => {
            let kind = part.kind();
            let content = PageContent::load((kind, id)).await?;
            json!({
                "id": id.to_string(),
                "content_type": content_type.label(),
                "name": content.name(),
                "body": content.as_utf8()?,
                "body_format": content_type.body_format(),
            })
        }
        #[cfg(feature = "page-builder")]
        ContentType::Builder(source) => builder::get(source, id).await?,
    };

    Ok(serde_json::to_string_pretty(&result)?)
}

async fn tool_create_content(args: Value) -> Result<String, Error> {
    let content_type = ContentType::parse(&args)?;
    let name = required_str(&args, "name")?.to_string();
    let body = required_str(&args, "body")?.to_string();

    let id = match content_type {
        ContentType::Page(part) => {
            let kind = part.kind();
            reject_field(&args, "description", content_type)?;
            reject_field(&args, "category", content_type)?;

            let id = Ulid::new();
            PageContent::new_with_id(id, kind, name, body.as_bytes())
                .store()
                .await?;
            id
        }
        #[cfg(feature = "page-builder")]
        ContentType::Builder(source) => builder::create(source, name, body, &args).await?,
    };

    Ok(serde_json::to_string_pretty(&json!({
        "id": id.to_string(),
        "content_type": content_type.label(),
        "status": "created",
    }))?)
}

async fn tool_update_content(args: Value) -> Result<String, Error> {
    let content_type = ContentType::parse(&args)?;
    let id = parse_ulid(&args, "id")?;

    match content_type {
        ContentType::Page(part) => {
            let kind = part.kind();
            reject_field(&args, "description", content_type)?;
            reject_field(&args, "category", content_type)?;

            let mut content = PageContent::load((kind, id)).await?;
            if let Some(name) = optional_str(&args, "name") {
                content.set_name(name);
            }
            if let Some(body) = optional_str(&args, "body") {
                content.clear();
                content.extend_from_slice(body.as_bytes());
            }
            content.store().await?;
        }
        #[cfg(feature = "page-builder")]
        ContentType::Builder(source) => builder::update(source, id, &args).await?,
    }

    Ok(serde_json::to_string_pretty(&json!({
        "id": id.to_string(),
        "content_type": content_type.label(),
        "status": "updated",
    }))?)
}

async fn tool_patch_content(args: Value) -> Result<String, Error> {
    let content_type = ContentType::parse(&args)?;
    let id = parse_ulid(&args, "id")?;
    let old_string = required_str(&args, "old_string")?;
    let new_string = required_str(&args, "new_string")?;
    let replace_all = args
        .get("replace_all")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);

    // Load, patch, validate, and persist the body/source in one pass per type.
    let (patched, replacements, start) = match content_type {
        ContentType::Page(part) => {
            let kind = part.kind();
            let mut content = PageContent::load((kind, id)).await?;
            let result = patch_text(content.as_utf8()?, old_string, new_string, replace_all)?;
            content.clear();
            content.extend_from_slice(result.0.as_bytes());
            content.store().await?;
            result
        }
        #[cfg(feature = "page-builder")]
        ContentType::Builder(source) => {
            builder::patch(source, id, old_string, new_string, replace_all).await?
        }
    };

    Ok(serde_json::to_string_pretty(&json!({
        "status": "patched",
        "content_type": content_type.label(),
        "id": id.to_string(),
        "replacements": replacements,
        "preview": change_preview(&patched, start, new_string.len()),
    }))?)
}

/// Perform an exact-match find-and-replace, returning the patched text,
/// the number of replacements made, and the byte offset of the first
/// change (for a context preview). Errors if `old` is absent, or present
/// more than once when `replace_all` is false, so a caller never edits
/// the wrong spot.
fn patch_text(
    current: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Result<(String, usize, usize), Error> {
    if old.is_empty() {
        bail!("old_string must not be empty");
    }

    let count = current.matches(old).count();
    if count == 0 {
        bail!("old_string was not found in the content");
    }
    if count > 1 && !replace_all {
        bail!(
            "old_string is not unique ({count} occurrences). Add surrounding context to target one occurrence, or set replace_all to change every occurrence."
        );
    }

    let start = current.find(old).expect("at least one occurrence exists");
    let patched = if replace_all {
        current.replace(old, new)
    } else {
        current.replacen(old, new, 1)
    };
    let replacements = if replace_all { count } else { 1 };

    Ok((patched, replacements, start))
}

/// Build a short, char-boundary-safe snippet of `patched` around the
/// change at `start` (length `new_len`), so a caller can confirm what was
/// edited.
fn change_preview(patched: &str, start: usize, new_len: usize) -> String {
    const PAD: usize = 50;

    let mut from = start.saturating_sub(PAD);
    while from > 0 && !patched.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = (start + new_len + PAD).min(patched.len());
    while to < patched.len() && !patched.is_char_boundary(to) {
        to += 1;
    }

    let prefix = if from > 0 { "…" } else { "" };
    let suffix = if to < patched.len() { "…" } else { "" };
    format!("{}{}{}", prefix, &patched[from..to], suffix)
}

// ==================== Entity tools ====================

async fn tool_list_entities(args: Value) -> Result<String, Error> {
    let kind_filter = match optional_str(&args, "kind") {
        Some(kind) => Some(parse_entity_kind(kind)?.as_ref().to_string()),
        None => None,
    };

    let rows = sqlx::query!(
        r#"SELECT "slug", "kind", "target", "publish" FROM "entities" ORDER BY "created" DESC"#
    )
    .fetch_all(db())
    .await?;

    let items: Vec<Value> = rows
        .into_iter()
        .filter(|row| kind_filter.as_deref().is_none_or(|kind| row.kind == kind))
        .map(|row| {
            json!({
                "slug": row.slug,
                "kind": row.kind,
                "target": row.target,
                "published": row.publish,
            })
        })
        .collect();

    Ok(serde_json::to_string_pretty(&items)?)
}

async fn tool_get_entity(args: Value) -> Result<String, Error> {
    let slug = required_str(&args, "slug")?.to_string();
    let entity = Entity::load(slug).await?;

    Ok(serde_json::to_string_pretty(&json!({
        "slug": entity.slug(),
        "kind": entity.kind().as_ref(),
        "target": entity.target().value_string(),
        "published": entity.publish(),
        "password": entity.password(),
        "created": entity.created().to_string(),
    }))?)
}

async fn tool_create_entity(args: Value) -> Result<String, Error> {
    let slug = required_str(&args, "slug")?.trim().to_string();
    if slug.is_empty() {
        bail!("slug is required");
    }
    if Entity::slug_exists(&slug).await? {
        bail!("An entity with slug '{slug}' already exists");
    }

    let kind = parse_entity_kind(required_str(&args, "kind")?)?;
    let target = EntityTarget::parse_for_kind(kind, optional_str(&args, "target"))?;
    let publish = args
        .get("publish")
        .and_then(|value| value.as_bool())
        .unwrap_or(true);

    let entity = Entity::new_with_publish(&slug, kind, target, publish);
    entity.store().await?;
    announce_if_published(&entity).await;
    log_activity(
        None,
        entity_change(&kind, PageChange::EntityCreate),
        None,
        entity.target().as_ulid(),
        format!("slug={slug} kind={}", kind.as_ref()),
    )
    .await?;

    Ok(serde_json::to_string_pretty(&json!({
        "slug": slug,
        "status": "created",
    }))?)
}

/// A project or event this tool publishes for the first time tells its
/// submitter, as it would published from the Engine Room. The entity is
/// stored either way, so a failure here is logged rather than returned.
async fn announce_if_published(entity: &Entity) {
    if let Err(err) = crate::submission::entity_published(entity).await {
        tracing::error!(
            slug = entity.slug(),
            ?err,
            "Could not record or announce the publication"
        );
    }
}

async fn tool_update_entity(args: Value) -> Result<String, Error> {
    let slug = required_str(&args, "slug")?.to_string();
    let existing = Entity::load(slug.clone()).await?;

    // Determine the (possibly new) kind, then resolve the target under
    // that kind. If the kind changed but no new target was supplied,
    // reinterpret the existing target string under the new kind.
    let kind = match optional_str(&args, "kind") {
        Some(kind) => parse_entity_kind(kind)?,
        None => *existing.kind(),
    };

    let existing_target = existing.target().value_string();
    let target = if field_present(&args, "target") {
        EntityTarget::parse_for_kind(kind, optional_str(&args, "target"))?
    } else if optional_str(&args, "kind").is_some() {
        EntityTarget::parse_for_kind(kind, Some(existing_target.as_str()))?
    } else {
        existing.target().clone()
    };

    let publish = args
        .get("publish")
        .and_then(|value| value.as_bool())
        .unwrap_or(existing.publish());

    let password = match args.get("password") {
        None => existing.password().map(|s| s.to_string()),
        Some(Value::Null) => None,
        Some(value) => {
            let s = value
                .as_str()
                .ok_or_else(|| anyhow!("password must be a string"))?;
            if s.trim().is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        }
    };

    let entity = existing
        .with_kind(kind)
        .with_target(target)
        .with_publish(publish)
        .with_password(password);
    entity.store().await?;
    announce_if_published(&entity).await;
    log_activity(
        None,
        entity_change(&kind, PageChange::EntityUpdate),
        None,
        entity.target().as_ulid(),
        format!("slug={slug} kind={}", kind.as_ref()),
    )
    .await?;

    Ok(serde_json::to_string_pretty(&json!({
        "slug": slug,
        "status": "updated",
    }))?)
}

// ==================== Argument helpers ====================

fn optional_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|value| value.as_str())
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, Error> {
    optional_str(args, key).ok_or_else(|| anyhow!("Missing required parameter: {key}"))
}

/// Whether `key` is present with a non-null value.
fn field_present(args: &Value, key: &str) -> bool {
    args.get(key).is_some_and(|value| !value.is_null())
}

/// Reject a field that does not apply to the given content type, so a
/// caller never silently loses data they expected to set.
fn reject_field(args: &Value, key: &str, content_type: ContentType) -> Result<(), Error> {
    if field_present(args, key) {
        bail!(
            "The '{key}' field does not apply to {}",
            content_type.label()
        );
    }
    Ok(())
}

fn parse_ulid(args: &Value, key: &str) -> Result<Ulid, Error> {
    let value = required_str(args, key)?;
    value
        .parse::<Ulid>()
        .map_err(|_| anyhow!("Invalid {key} (expected a ULID): {value}"))
}

fn parse_entity_kind(kind: &str) -> Result<EntityKind, Error> {
    EntityKind::from_str(kind).map_err(|_| {
        anyhow!(
            "Unknown entity kind '{kind}'. Expected one of: Redirect, RawHtml, DressedHtml, WordPress, Wysiwyg, PageBuilder, Form, Project, Event, Placeholder"
        )
    })
}

// ==================== Tool schemas ====================

pub(crate) fn get_tools() -> Value {
    let mut tools = json!([
        {
            "name": "list_content",
            "description": "List page content of a given type. Returns id, name, and (where applicable) description/category for each item.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": content_type_schema(),
                },
                "required": ["content_type"]
            }
        },
        {
            "name": "get_content",
            "description": "Get a single content item by id, including its full body. For simple_page the body is Quill Delta JSON; for raw_html_page it is HTML; for component_page and component it is page-builder template source. For component_page and component the response also includes a 'slots' list (path, component_id, filled) describing insertion points for insert_component.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": content_type_schema(),
                    "id": { "type": "string", "description": "The ULID of the content item" }
                },
                "required": ["content_type", "id"]
            }
        },
        {
            "name": "create_content",
            "description": "Create a new content item and return its id. 'description' applies only to component_page and component; 'category' applies only to component.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": content_type_schema(),
                    "name": { "type": "string", "description": "Human-readable name/title" },
                    "body": { "type": "string", "description": "The content body. HTML for raw_html_page, Quill Delta JSON for simple_page, template source for component_page and component." },
                    "description": { "type": "string", "description": "Optional description (component_page and component only)" },
                    "category": { "type": "string", "description": "Optional category (component only; defaults to 'general')" }
                },
                "required": ["content_type", "name", "body"]
            }
        },
        {
            "name": "update_content",
            "description": "Update fields of an existing content item. Only the fields you provide are changed. 'description' applies only to component_page and component; 'category' applies only to component.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": content_type_schema(),
                    "id": { "type": "string", "description": "The ULID of the content item" },
                    "name": { "type": "string", "description": "New name/title" },
                    "body": { "type": "string", "description": "New body (see create_content for the expected format)" },
                    "description": { "type": "string", "description": "New description (component_page and component only)" },
                    "category": { "type": "string", "description": "New category (component only)" }
                },
                "required": ["content_type", "id"]
            }
        },
        {
            "name": "patch_content",
            "description": "Find-and-replace text within a content item's stored body/source, for targeted wording or markup edits without rewriting the whole item. 'old_string' must occur exactly once unless 'replace_all' is true. Patches the source for component_page/component (including baked component output; re-validated after), the HTML for raw_html_page, and the Quill Delta JSON for simple_page (match the exact text run as stored — fetch it with get_content first). Returns the number of replacements and a preview of the change site.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": content_type_schema(),
                    "id": { "type": "string", "description": "The ULID of the content item" },
                    "old_string": { "type": "string", "description": "Exact text to find. Must occur exactly once unless replace_all is set; include surrounding context to disambiguate." },
                    "new_string": { "type": "string", "description": "Replacement text" },
                    "replace_all": { "type": "boolean", "description": "Replace every occurrence instead of requiring a unique match (default false)" }
                },
                "required": ["content_type", "id", "old_string", "new_string"]
            }
        },
        {
            "name": "list_entities",
            "description": "List entity (slug routing) records, optionally filtered by kind. Returns slug, kind, target, and published status.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": entity_kind_schema("Optional kind to filter by")
                }
            }
        },
        {
            "name": "get_entity",
            "description": "Get a single entity record by slug, including its kind, target, published status, and password (if any).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "The entity slug" }
                },
                "required": ["slug"]
            }
        },
        {
            "name": "create_entity",
            "description": "Create a new entity (slug) pointing at a target. The target's meaning depends on kind: a URL for Redirect, a ULID for content/page/project/event kinds, a page URL string for WordPress, and empty for Placeholder.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "The slug to create (must be unique)" },
                    "kind": entity_kind_schema("The entity kind"),
                    "target": { "type": "string", "description": "The target value, interpreted according to kind" },
                    "publish": { "type": "boolean", "description": "Whether the entity is published (default true)" }
                },
                "required": ["slug", "kind", "target"]
            }
        },
        {
            "name": "update_entity",
            "description": "Update an existing entity identified by slug. Only the fields you provide are changed. Set 'password' to null or an empty string to remove an existing password.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "slug": { "type": "string", "description": "The slug identifying the entity to update" },
                    "kind": entity_kind_schema("New kind"),
                    "target": { "type": "string", "description": "New target value, interpreted according to kind" },
                    "publish": { "type": "boolean", "description": "New published status" },
                    "password": { "type": ["string", "null"], "description": "New access password, or null/empty to clear" }
                },
                "required": ["slug"]
            }
        }
    ]);

    let list = tools
        .as_array_mut()
        .expect("the tool list is an array literal");
    #[cfg(feature = "page-builder")]
    list.extend(builder::tool_definitions());
    list.extend(super::editor_pages::tool_definitions());
    list.extend(super::email::tool_definitions());
    list.extend(super::golinks::tool_definitions());
    list.extend(super::browser_session::tool_definitions());
    list.extend(super::query::tool_definitions());

    tools
}

fn content_type_schema() -> Value {
    json!({
        "type": "string",
        "enum": ContentType::NAMES,
        "description": if cfg!(feature = "page-builder") {
            "The kind of content: raw_html_page (bare HTML), dressed_html_page (HTML rendered inside the site's standard dressing), simple_page (Quill Delta JSON), component_page, or component"
        } else {
            "The kind of content: raw_html_page (bare HTML) or dressed_html_page (HTML rendered inside the site's standard dressing)"
        }
    })
}

fn entity_kind_schema(description: &str) -> Value {
    json!({
        "type": "string",
        "enum": [
            "Redirect", "RawHtml", "DressedHtml", "WordPress", "Wysiwyg",
            "PageBuilder", "Form", "Project", "Event", "Placeholder"
        ],
        "description": description
    })
}
