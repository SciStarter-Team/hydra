//! The content tools' page-builder half: component pages and components,
//! their slots, and composing components into them. Built only with the
//! `page-builder` feature, as the builder itself is.

use anyhow::{Error, anyhow, bail};
use common::{shared::db, timestring::TimeString};
use serde_json::{Value, json};
use ulid::Ulid;

use super::{ContentType, optional_str, parse_ulid, patch_text, reject_field, required_str};
use crate::builder::context::{Context, ContextMode};
use crate::builder::render::{CompiledTemplate, render};
use crate::pagebuilder::source::{
    clear_slot, compose_component_into_slot, extract_slots, move_slot_content, replace_component,
    resize_container,
};
use crate::pagebuilder::{PageBuilderComponent, PageBuilderPage};
use crate::peering::LoadStorePeered;

/// The two content types backed by page-builder source.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Source {
    Page,
    Component,
}

impl Source {
    /// The content type named in `args`, which the composition and preview
    /// tools need to be one of these two.
    fn parse(args: &Value) -> Result<Source, Error> {
        match ContentType::parse(args)? {
            ContentType::Builder(source) => Ok(source),
            other => bail!(
                "This tool applies only to component_page and component, not {}",
                other.label()
            ),
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Source::Page => "component_page",
            Source::Component => "component",
        }
    }
}

/// The tools this module answers, if `name` is one of them.
pub(super) async fn dispatch(name: &str, args: Value) -> Option<Result<String, Error>> {
    Some(match name {
        "insert_component" => tool_insert_component(args).await,
        "replace_component" => tool_replace_component(args).await,
        "resize_container" => tool_resize_container(args).await,
        "move_content" => tool_move_content(args).await,
        "clear_slot" => tool_clear_slot(args).await,
        "render_preview" => tool_render_preview(args).await,
        _ => return None,
    })
}

// ==================== Content tools ====================

pub(super) async fn list(source: Source) -> Result<Vec<Value>, Error> {
    Ok(match source {
        Source::Page => PageBuilderPage::list()
            .await?
            .into_iter()
            .map(|page| {
                json!({
                    "id": page.page_id.to_string(),
                    "name": page.name,
                    "description": page.description,
                    "updated": page.updated.to_string(),
                })
            })
            .collect(),
        Source::Component => PageBuilderComponent::list(None)
            .await?
            .into_iter()
            .map(|component| {
                json!({
                    "id": component.component_id.to_string(),
                    "name": component.name,
                    "description": component.description,
                    "category": component.category,
                    "updated": component.updated.to_string(),
                })
            })
            .collect(),
    })
}

pub(super) async fn get(source: Source, id: Ulid) -> Result<Value, Error> {
    let content_type = ContentType::Builder(source);
    Ok(match source {
        Source::Page => {
            let page = PageBuilderPage::load(id).await?;
            json!({
                "id": page.page_id.to_string(),
                "content_type": content_type.label(),
                "name": page.name,
                "description": page.description,
                "body": page.source,
                "body_format": content_type.body_format(),
                "slots": slots_json(&page.source),
                "created": page.created.to_string(),
                "updated": page.updated.to_string(),
            })
        }
        Source::Component => {
            let component = PageBuilderComponent::load(id).await?;
            json!({
                "id": component.component_id.to_string(),
                "content_type": content_type.label(),
                "name": component.name,
                "description": component.description,
                "category": component.category,
                "body": component.source,
                "body_format": content_type.body_format(),
                "slots": slots_json(&component.source),
                "created": component.created.to_string(),
                "updated": component.updated.to_string(),
            })
        }
    })
}

pub(super) async fn create(
    source: Source,
    name: String,
    body: String,
    args: &Value,
) -> Result<Ulid, Error> {
    Ok(match source {
        Source::Page => {
            reject_field(args, "category", ContentType::Builder(source))?;
            validate_template_source(&body)?;

            let mut page = PageBuilderPage::new(name, body);
            if let Some(description) = optional_str(args, "description") {
                page = page.with_description(description);
            }
            page.store().await?;
            page.page_id
        }
        Source::Component => {
            validate_source_for(source, &body)?;

            let mut component = PageBuilderComponent::new(name, body);
            if let Some(description) = optional_str(args, "description") {
                component = component.with_description(description);
            }
            if let Some(category) = optional_str(args, "category") {
                component = component.with_category(category);
            }
            component.store().await?;
            component.component_id
        }
    })
}

pub(super) async fn update(source: Source, id: Ulid, args: &Value) -> Result<(), Error> {
    match source {
        Source::Page => {
            reject_field(args, "category", ContentType::Builder(source))?;

            let mut page = PageBuilderPage::load(id).await?;
            if let Some(name) = optional_str(args, "name") {
                page.name = name.to_string();
            }
            if let Some(description) = optional_str(args, "description") {
                page.description = description.to_string();
            }
            if let Some(body) = optional_str(args, "body") {
                validate_template_source(body)?;
                page.set_source(body);
            }
            page.updated = TimeString::now();
            page.store().await?;
        }
        Source::Component => {
            let mut component = PageBuilderComponent::load(id).await?;
            if let Some(name) = optional_str(args, "name") {
                component.name = name.to_string();
            }
            if let Some(description) = optional_str(args, "description") {
                component.description = description.to_string();
            }
            if let Some(category) = optional_str(args, "category") {
                component.category = category.to_string();
            }
            if let Some(body) = optional_str(args, "body") {
                validate_source_for(source, body)?;
                component.set_source(body);
            }
            component.updated = TimeString::now();
            component.store().await?;
        }
    }
    Ok(())
}

/// `patch_content` on page-builder source: the patched source, the number
/// of replacements, and where the first one is.
pub(super) async fn patch(
    source: Source,
    id: Ulid,
    old_string: &str,
    new_string: &str,
    replace_all: bool,
) -> Result<(String, usize, usize), Error> {
    Ok(match source {
        Source::Page => {
            let mut page = PageBuilderPage::load(id).await?;
            let result = patch_text(&page.source, old_string, new_string, replace_all)?;
            validate_template_source(&result.0)?;
            page.set_source(&result.0);
            page.store().await?;
            result
        }
        Source::Component => {
            let mut component = PageBuilderComponent::load(id).await?;
            let result = patch_text(&component.source, old_string, new_string, replace_all)?;
            validate_source_for(source, &result.0)?;
            component.set_source(&result.0);
            component.store().await?;
            result
        }
    })
}

// ==================== Page composition tools ====================

/// Extract a JSON object argument as an ordered list of string pairs.
/// Scalar JSON values (string/number/bool) are accepted and stringified;
/// an absent or null key yields an empty list.
fn object_to_pairs(args: &Value, key: &str) -> Result<Vec<(String, String)>, Error> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| {
                let value = match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    Value::Bool(b) => b.to_string(),
                    Value::Null => String::new(),
                    _ => {
                        bail!("Value for '{k}' in '{key}' must be a string, number, or boolean")
                    }
                };
                Ok((k.clone(), value))
            })
            .collect(),
        Some(_) => bail!("'{key}' must be an object"),
    }
}

/// Render a component into a (single-occupancy) slot, replacing whatever
/// occupied it. The shared `place` helper for `insert_component`.
async fn place_in_slot(
    content_type: Source,
    id: Ulid,
    slot_path: &str,
    component: &PageBuilderComponent,
    params: &[(String, String)],
) -> Result<(), Error> {
    match content_type {
        Source::Page => {
            let mut page = PageBuilderPage::load(id).await?;
            let new_source =
                compose_component_into_slot(&page.source, slot_path, component, params, db())
                    .await?;
            validate_source_for(content_type, &new_source)?;
            page.set_source(&new_source);
            page.store().await?;
        }
        Source::Component => {
            let mut target = PageBuilderComponent::load(id).await?;
            let new_source =
                compose_component_into_slot(&target.source, slot_path, component, params, db())
                    .await?;
            validate_source_for(content_type, &new_source)?;
            target.set_source(&new_source);
            target.store().await?;
        }
    }
    Ok(())
}

async fn tool_insert_component(args: Value) -> Result<String, Error> {
    let content_type = Source::parse(&args)?;

    let id = parse_ulid(&args, "id")?;
    let slot_path = required_str(&args, "slot_path")?.to_string();
    let component_id = parse_ulid(&args, "component_id")?;
    let params = object_to_pairs(&args, "params")?;

    let component = PageBuilderComponent::load(component_id).await?;
    place_in_slot(content_type, id, &slot_path, &component, &params).await?;

    Ok(serde_json::to_string_pretty(&json!({
        "status": "placed",
        "content_type": content_type.label(),
        "id": id.to_string(),
        "component_id": component_id.to_string(),
        "slot_path": slot_path,
    }))?)
}

async fn tool_replace_component(args: Value) -> Result<String, Error> {
    let content_type = Source::parse(&args)?;
    let id = parse_ulid(&args, "id")?;
    let slot_path = required_str(&args, "slot_path")?.to_string();
    let component_id = parse_ulid(&args, "component_id")?;
    let params = object_to_pairs(&args, "params")?;
    let slot_map = object_to_pairs(&args, "slot_map")?;

    let component = PageBuilderComponent::load(component_id).await?;

    match content_type {
        Source::Page => {
            let mut page = PageBuilderPage::load(id).await?;
            let new_source = replace_component(
                &page.source,
                &slot_path,
                &component,
                &params,
                &slot_map,
                db(),
            )
            .await?;
            validate_source_for(content_type, &new_source)?;
            page.set_source(&new_source);
            page.store().await?;
        }
        Source::Component => {
            let mut target = PageBuilderComponent::load(id).await?;
            let new_source = replace_component(
                &target.source,
                &slot_path,
                &component,
                &params,
                &slot_map,
                db(),
            )
            .await?;
            validate_source_for(content_type, &new_source)?;
            target.set_source(&new_source);
            target.store().await?;
        }
    }

    Ok(serde_json::to_string_pretty(&json!({
        "status": "replaced",
        "content_type": content_type.label(),
        "id": id.to_string(),
        "slot_path": slot_path,
        "component_id": component_id.to_string(),
    }))?)
}

/// Load a page/component, apply a synchronous source transformation,
/// compile-validate, and store. Shared by the slot-editing tools.
async fn apply_source_edit<F>(content_type: Source, id: Ulid, edit: F) -> Result<(), Error>
where
    F: FnOnce(&str) -> Result<String, Error>,
{
    match content_type {
        Source::Page => {
            let mut page = PageBuilderPage::load(id).await?;
            let new_source = edit(&page.source)?;
            validate_source_for(content_type, &new_source)?;
            page.set_source(&new_source);
            page.store().await?;
        }
        Source::Component => {
            let mut component = PageBuilderComponent::load(id).await?;
            let new_source = edit(&component.source)?;
            validate_source_for(content_type, &new_source)?;
            component.set_source(&new_source);
            component.store().await?;
        }
    }
    Ok(())
}

async fn tool_move_content(args: Value) -> Result<String, Error> {
    let content_type = Source::parse(&args)?;
    let id = parse_ulid(&args, "id")?;
    let from = required_str(&args, "from")?.to_string();
    let to = required_str(&args, "to")?.to_string();

    apply_source_edit(content_type, id, |source| {
        move_slot_content(source, &from, &to)
    })
    .await?;

    Ok(serde_json::to_string_pretty(&json!({
        "status": "moved",
        "content_type": content_type.label(),
        "id": id.to_string(),
        "from": from,
        "to": to,
    }))?)
}

async fn tool_clear_slot(args: Value) -> Result<String, Error> {
    let content_type = Source::parse(&args)?;
    let id = parse_ulid(&args, "id")?;
    let slot_path = required_str(&args, "slot_path")?.to_string();

    apply_source_edit(content_type, id, |source| clear_slot(source, &slot_path)).await?;

    Ok(serde_json::to_string_pretty(&json!({
        "status": "cleared",
        "content_type": content_type.label(),
        "id": id.to_string(),
        "slot_path": slot_path,
    }))?)
}

async fn tool_resize_container(args: Value) -> Result<String, Error> {
    let content_type = Source::parse(&args)?;
    let id = parse_ulid(&args, "id")?;
    let slot_path = required_str(&args, "slot_path")?.to_string();
    let count = match args.get("count") {
        Some(Value::Number(n)) => n
            .as_u64()
            .ok_or_else(|| anyhow!("count must be a non-negative integer"))?
            as usize,
        Some(Value::String(s)) => s
            .parse::<usize>()
            .map_err(|_| anyhow!("count must be a non-negative integer"))?,
        _ => bail!("Missing required parameter: count (a non-negative integer)"),
    };

    match content_type {
        Source::Page => {
            let mut page = PageBuilderPage::load(id).await?;
            let new_source = resize_container(&page.source, &slot_path, count, db()).await?;
            validate_source_for(content_type, &new_source)?;
            page.set_source(&new_source);
            page.store().await?;
        }
        Source::Component => {
            let mut component = PageBuilderComponent::load(id).await?;
            let new_source = resize_container(&component.source, &slot_path, count, db()).await?;
            validate_source_for(content_type, &new_source)?;
            component.set_source(&new_source);
            component.store().await?;
        }
    }

    Ok(serde_json::to_string_pretty(&json!({
        "status": "resized",
        "content_type": content_type.label(),
        "id": id.to_string(),
        "slot_path": slot_path,
        "count": count,
    }))?)
}

async fn tool_render_preview(args: Value) -> Result<String, Error> {
    let content_type = Source::parse(&args)?;
    let id = parse_ulid(&args, "id")?;

    // For a component, bind its declared parameter defaults so the
    // preview shows representative content rather than empty values.
    let (source, bind_defaults) = match content_type {
        Source::Page => (PageBuilderPage::load(id).await?.source, false),
        Source::Component => (PageBuilderComponent::load(id).await?.source, true),
    };

    let ctx = Context::new(db(), &None, ContextMode::Presenting)?;
    if bind_defaults {
        if let Ok(compiled) = CompiledTemplate::compile(&source) {
            for param in compiled.extract_params() {
                if let Some(default) = param.default {
                    ctx.bind_string(&param.name, &default.to_string())?;
                }
            }
        }
    }

    let html = render(&ctx, &source).await?;
    Ok(truncate_on_char_boundary(html, 60_000))
}

/// Truncate a string to at most `max` bytes, ending on a UTF-8 char
/// boundary, appending a note when truncation occurs.
fn truncate_on_char_boundary(s: String, max: usize) -> String {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n\n…[truncated, {} bytes total]", &s[..end], s.len())
}

/// Summarize a page-builder source's slots for the `get_content`
/// response, so callers can discover insertion points.
fn slots_json(source: &str) -> Value {
    match extract_slots(source) {
        Ok(slots) => Value::Array(
            slots
                .iter()
                .map(|slot| {
                    json!({
                        "path": slot.path,
                        "component_id": slot.component_id.map(|c| c.to_string()),
                        "filled": !slot.is_empty,
                    })
                })
                .collect(),
        ),
        Err(_) => Value::Array(Vec::new()),
    }
}

/// Validate that page-builder template source compiles, mirroring the check
/// the admin editor performs before saving a component or page.
fn validate_template_source(source: &str) -> Result<(), Error> {
    crate::builder::render::CompiledTemplate::compile(source)
        .map_err(|e| anyhow!("Invalid template source: {e}"))?;
    Ok(())
}

/// Validate source about to be written back to content of `content_type`.
///
/// A page only has to compile. A component is held to
/// [`PageBuilderComponent::check_source`] as well -- and is held to it
/// whether the source was typed or composed, because a component's source is
/// rendered every time the component is placed, so a `{$ tr $}` sitting in it
/// freezes the phrase however it got there. Composing a component that says
/// `{$^ tr "..." $}` into another *component* bakes exactly that, and the
/// result really is broken rather than merely looking it: nesting a level
/// deeper wants one more `^`, the way `{$^ slot $}` does.
fn validate_source_for(content_type: Source, source: &str) -> Result<(), Error> {
    match content_type {
        Source::Component => PageBuilderComponent::check_source(source),
        Source::Page => validate_template_source(source),
    }
}

pub(super) fn tool_definitions() -> Vec<Value> {
    let tools = json!([
        {
            "name": "insert_component",
            "description": "Place a component into a single slot of a component_page or component, replacing whatever occupied it (slots hold one component each). 'params' sets the component's scalar parameters. To put prose/content in a region, place a Rich Text (or similar) component into that slot. For a list of N items, place a count-container (e.g. Multiple Slots with count=N), then place one component into each generated slot. Use get_content to see the available slots.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": { "type": "string", "enum": ["component_page", "component"], "description": "The kind of target that contains the slot" },
                    "id": { "type": "string", "description": "ULID of the target component_page or component" },
                    "slot_path": { "type": "string", "description": "Path of the slot to place into, as reported by get_content's 'slots'" },
                    "component_id": { "type": "string", "description": "ULID of the component to place" },
                    "params": { "type": "object", "description": "Scalar parameter values for the component, e.g. {\"title\": \"...\", \"image_url\": \"...\"}", "additionalProperties": { "type": "string" } }
                },
                "required": ["content_type", "id", "slot_path", "component_id"]
            }
        },
        {
            "name": "replace_component",
            "description": "Swap the component occupying a slot for a different one, carrying the component placed in each of its slots across per 'slot_map' (old slot name → new slot name) — e.g. {\"sidebar\": \"col_1\", \"main\": \"col_2\"} for Two Column → Three Column. If omitted, a single occupied slot is auto-mapped when unambiguous; otherwise you're asked for the map so nothing is dropped. 'params' configure the new component. With nothing to keep, this is a plain replace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": { "type": "string", "enum": ["component_page", "component"], "description": "The kind of target that contains the slot" },
                    "id": { "type": "string", "description": "ULID of the target component_page or component" },
                    "slot_path": { "type": "string", "description": "Path of the slot whose component is being replaced (from get_content's 'slots')" },
                    "component_id": { "type": "string", "description": "ULID of the new component to swap in" },
                    "params": { "type": "object", "description": "Scalar parameter values for the new component", "additionalProperties": { "type": "string" } },
                    "slot_map": { "type": "object", "description": "Map of old slot name → new slot name, e.g. {\"sidebar\": \"col_1\", \"main\": \"col_2\"}", "additionalProperties": { "type": "string" } }
                },
                "required": ["content_type", "id", "slot_path", "component_id"]
            }
        },
        {
            "name": "resize_container",
            "description": "Change the 'count' of a count-parameterized container (e.g. Multiple Slots) at a slot, regenerating its slots while preserving the components already placed in them. Growing adds empty slots; shrinking errors if it would drop an occupied slot (clear those first).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": { "type": "string", "enum": ["component_page", "component"], "description": "The kind of target that contains the container" },
                    "id": { "type": "string", "description": "ULID of the target component_page or component" },
                    "slot_path": { "type": "string", "description": "Path of the container slot to resize (from get_content's 'slots')" },
                    "count": { "type": "integer", "description": "New number of slots the container should generate" }
                },
                "required": ["content_type", "id", "slot_path", "count"]
            }
        },
        {
            "name": "move_content",
            "description": "Move the component placed in one slot into another slot (reorder or reparent), leaving the source slot empty and overwriting the target. Both slots must exist.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": { "type": "string", "enum": ["component_page", "component"], "description": "The kind of target that contains the slots" },
                    "id": { "type": "string", "description": "ULID of the target component_page or component" },
                    "from": { "type": "string", "description": "Slot path to move the component from (from get_content's 'slots')" },
                    "to": { "type": "string", "description": "Slot path to move it into (its existing content is overwritten)" }
                },
                "required": ["content_type", "id", "from", "to"]
            }
        },
        {
            "name": "clear_slot",
            "description": "Empty a slot — remove the component placed in it, leaving the slot itself in place. Use this to delete a placed component without removing its slot (the slot stays available, e.g. as a count-container's generated slot).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": { "type": "string", "enum": ["component_page", "component"], "description": "The kind of target that contains the slot" },
                    "id": { "type": "string", "description": "ULID of the target component_page or component" },
                    "slot_path": { "type": "string", "description": "Path of the slot to empty (from get_content's 'slots')" }
                },
                "required": ["content_type", "id", "slot_path"]
            }
        },
        {
            "name": "render_preview",
            "description": "Render a component_page or component to HTML in presenting mode so you can preview the output before publishing. For a component, its declared parameter defaults are applied. Returns the inner content HTML, without the surrounding site layout.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "content_type": { "type": "string", "enum": ["component_page", "component"], "description": "What to render" },
                    "id": { "type": "string", "description": "ULID of the component_page or component" }
                },
                "required": ["content_type", "id"]
            }
        }
    ]);
    match tools {
        Value::Array(tools) => tools,
        _ => unreachable!("the tool list is an array literal"),
    }
}
