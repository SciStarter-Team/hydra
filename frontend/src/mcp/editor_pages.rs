//! Staff tools for the content editors' pages ([`crate::editor`]): bringing
//! the pages made with the retired page builder into them.

use anyhow::{Error, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::editor::{
    convert,
    edit::{self, Author, Content},
    mcp::{Details, details_schema, report},
};
use crate::entity::{Entity, EntityKind};
use crate::peering::LoadStorePeered;

/// Who a change made through these tools is recorded as made by: no one
/// person, since the content MCP's tokens name no one.
const VIA: &str = "SciStarter Content MCP";

pub async fn dispatch(name: &str, arguments: Value) -> Option<Result<String, Error>> {
    Some(match name {
        "convert_to_editor_page" => match serde_json::from_value(arguments) {
            Ok(args) => convert_to_editor_page(args).await,
            Err(error) => Err(anyhow!("The arguments are wrong: {error}")),
        },
        _ => return None,
    })
}

#[derive(Deserialize)]
struct ConvertArgs {
    slug: String,
    html: Option<String>,
    #[serde(flatten)]
    details: Details,
    note: Option<String>,
}

async fn convert_to_editor_page(args: ConvertArgs) -> Result<String, Error> {
    let slug = args.slug.trim().trim_matches('/').to_string();
    let entity = Entity::load(slug.clone())
        .await
        .map_err(|_| anyhow!("There is no page at /{slug}."))?;
    if *entity.kind() != EntityKind::PageBuilder {
        return Err(anyhow!("/{slug} is not a page-builder page."));
    }
    let page_id = entity
        .target()
        .as_ulid()
        .ok_or_else(|| anyhow!("/{slug} names no page-builder page."))?;
    let (name, source) = convert::page_builder_page(page_id).await?;

    let given_html = args.html.is_some();
    let html = match args.html {
        Some(html) => html,
        None => convert::baked_html(&source)?,
    };
    let mut content = args.details.applied_to(Content::new(html.clone()))?;
    if content.title.trim().is_empty() {
        content.title = name;
    }

    let author = Author {
        user_id: None,
        via: VIA.to_string(),
    };
    match edit::adopt(&slug, content, &author, args.note).await {
        Err(refusal @ edit::Refusal::Problems { .. }) if !given_html => Err(anyhow!(
            "{refusal}\nThe page's HTML, as the page builder shows it, is below. Correct it, \
             and pass it as html.\n```html\n{html}\n```"
        )),
        outcome => report(outcome),
    }
}

pub fn tool_definitions() -> Vec<Value> {
    let mut properties = details_schema();
    properties.insert(
        "slug".into(),
        json!({"type": "string", "description": "The address of a page made with the page builder (an entity of kind PageBuilder)."}),
    );
    properties.insert(
        "html".into(),
        json!({"type": "string", "description": "The page's body as HTML. Leave it out to use the HTML the page builder shows; when that breaks the editors' rules, the refusal includes it to correct."}),
    );
    properties.insert(
        "note".into(),
        json!({"type": "string", "description": "What the change is, for the page's history."}),
    );

    vec![json!({
        "name": "convert_to_editor_page",
        "description": "Make a page built with the retired page builder an editors' page at the same address, so content editors' assistants can change it. It is checked as any editors' page is, and published if the page it replaces was. The title defaults to the page-builder page's name; give a description for search engines. read_design_guide on the editors' MCP has the rules its HTML must keep.",
        "inputSchema": {"type": "object", "properties": properties, "required": ["slug"]},
    })]
}
