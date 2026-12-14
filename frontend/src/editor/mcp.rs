//! The MCP server content editors' assistants connect to, at
//! [`EDITOR_MCP`](crate::oauth2::resource::EDITOR_MCP).
//!
//! An assistant connects as the editor who signs in and agrees to it, by
//! OAuth ([`crate::oauth2`]); each request carries a token granted the
//! `pages` scope for this server alone, and is refused once the editor is no
//! longer one. What the assistant does is done as that editor, and each
//! change records the assistant it came through.

use anyhow::{Error, anyhow, bail};
use poem::{Endpoint, EndpointExt, IntoResponse, Request, Response};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, Implementation, ListToolsResult,
        PaginatedRequestParams, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
};
use serde::Deserialize;
use serde_json::{Value, json};
use strum::IntoEnumIterator;
use ulid::Ulid;

use super::{
    edit::{self, Author, Content, Done},
    grant::ContentEditor,
    guide,
    images::EditorImage,
    metadata::PageType,
    page::{EditorPage, Revision},
};
use crate::{
    mcp::{SERVER_VERSION, server},
    oauth2::{
        bearer::{self, Refusal},
        client_document,
        resource::EDITOR_MCP,
        scope::Scope,
    },
    widget,
};

const SERVER_NAME: &str = "SciStarter Pages";
const DOMAIN: &str = env!("DOMAIN");

/// What the assistant is told when it connects.
const INSTRUCTIONS: &str = "\
These tools write pages on scistarter.org for a SciStarter content editor, who is the \
person you are working with. Before writing a page, read the design guide \
(read_design_guide), and see what pages there are (list_pages) and which pictures the \
editor has put in the image library (list_images). A page is HTML for its body, with \
details (title, description, picture, page type) that search engines and link previews \
read. Saving a page saves a draft: give the editor its preview address after each \
change, and publish only when they ask you to. Every save checks the page, and says \
what must be put right or is worth improving; tell the editor what it says.";

/// The endpoint serving the server, refusing any request without a token
/// for it.
pub fn endpoint() -> impl Endpoint {
    server::endpoint(|| EditorServer).around(authenticate)
}

/// Who is calling: the editor, and the assistant they connected.
#[derive(Debug, Clone)]
struct Caller {
    user_id: Ulid,
    assistant: String,
}

impl Caller {
    fn author(&self) -> Author {
        Author {
            user_id: Some(self.user_id),
            via: self.assistant.clone(),
        }
    }
}

/// Refuse a request without a token for this server granted `pages`, or
/// from someone no longer an editor; otherwise record who is calling.
async fn authenticate<E: Endpoint>(next: E, mut request: Request) -> poem::Result<Response> {
    let token = match bearer::authorize(request.headers(), &EDITOR_MCP, Scope::Pages).await {
        Ok(token) => token,
        Err(refusal) => return Ok(refusal.response(&EDITOR_MCP)),
    };

    let user_id: Ulid = token
        .user_id
        .parse()
        .map_err(|_| poem::Error::from(anyhow!("a token names no user")))?;
    if !ContentEditor::is_editor(user_id).await? {
        return Ok(Refusal::Insufficient(Scope::Pages).response(&EDITOR_MCP));
    }

    let assistant = client_document::resolve(&token.client_id)
        .await
        .map(|client| client.client_name)
        .unwrap_or_else(|_| "An assistant".to_string());

    request
        .extensions_mut()
        .insert(Caller { user_id, assistant });
    Ok(next.call(request).await?.into_response())
}

struct EditorServer;

impl ServerHandler for EditorServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, SERVER_VERSION))
            .with_instructions(INSTRUCTIONS)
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
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let result = match server::caller::<Caller>(&context) {
            Some(caller) => {
                call(&request.name, server::arguments(request.arguments), &caller).await
            }
            None => Err(anyhow!("Sign in to SciStarter again to use this tool.")),
        };

        Ok(server::text_result(result).into())
    }
}

/// Run the tool called `name`.
async fn call(name: &str, arguments: Value, caller: &Caller) -> Result<String, Error> {
    match name {
        "read_design_guide" => read_design_guide(parse(arguments)?),
        "list_widgets" => Ok(list_widgets()),
        "list_images" => list_images(parse(arguments)?).await,
        "list_pages" => list_pages().await,
        "get_page" => get_page(parse(arguments)?).await,
        "create_page" => create_page(parse(arguments)?, caller).await,
        "edit_page" => edit_page(parse(arguments)?, caller).await,
        "replace_page" => replace_page(parse(arguments)?, caller).await,
        "rename_page" => {
            let args: RenameArgs = parse(arguments)?;
            report(edit::rename(&args.slug, &args.new_slug, &caller.author()).await)
        }
        "publish_page" => {
            let args: VersionedArgs = parse(arguments)?;
            report(edit::publish(&args.slug, args.base_version, &caller.author()).await)
        }
        "unpublish_page" => {
            let args: SlugArgs = parse(arguments)?;
            report(edit::unpublish(&args.slug, &caller.author()).await)
        }
        "discard_draft" => {
            let args: VersionedArgs = parse(arguments)?;
            report(edit::discard_draft(&args.slug, args.base_version).await)
        }
        "list_revisions" => list_revisions(parse(arguments)?).await,
        "restore_revision" => {
            let args: RestoreArgs = parse(arguments)?;
            report(
                edit::restore(
                    &args.slug,
                    args.base_version,
                    args.version,
                    &caller.author(),
                    args.note,
                )
                .await,
            )
        }
        _ => bail!("There is no tool called {name}."),
    }
}

/// A tool's arguments, as the type it takes them as.
fn parse<T: for<'de> Deserialize<'de>>(arguments: Value) -> Result<T, Error> {
    serde_json::from_value(arguments).map_err(|error| anyhow!("The arguments are wrong: {error}"))
}

#[derive(Deserialize)]
struct TopicArgs {
    topic: Option<String>,
}

fn read_design_guide(args: TopicArgs) -> Result<String, Error> {
    match args
        .topic
        .as_deref()
        .map(str::trim)
        .filter(|topic| !topic.is_empty())
    {
        None => guide::overview(),
        Some(topic) => guide::topic(topic),
    }
}

fn list_widgets() -> String {
    let mut text = String::from(
        "Place a widget as <ss-widget name=\"NAME\" PARAMETER=\"VALUE\"></ss-widget>.\n",
    );
    for widget in widget::all() {
        text.push_str(&format!(
            "\n## {} ({})\n\n{}\n",
            widget.name(),
            widget.label(),
            widget.description()
        ));
        if widget.params().is_empty() {
            text.push_str("\nIt takes no parameters.\n");
        } else {
            text.push_str("\nParameters:\n");
            for param in widget.params() {
                text.push_str(&format!(
                    "- {}{}: {}\n",
                    param.name,
                    if param.required { " (required)" } else { "" },
                    param.description
                ));
            }
        }
    }
    text
}

#[derive(Deserialize)]
struct SearchArgs {
    search: Option<String>,
}

async fn list_images(args: SearchArgs) -> Result<String, Error> {
    let images = EditorImage::listed(args.search.as_deref()).await?;
    if images.is_empty() {
        return Ok(format!(
            "The image library has no pictures{}. The editor can add them at \
             https://{DOMAIN}/-editor/images.",
            if args.search.is_some() {
                " that match"
            } else {
                ""
            }
        ));
    }

    let mut text = String::from(
        "Use a picture's address as an <img> src, and its description as the alt text. A copy \
         resized to fit a box is at the resized address with w and h changed (ask for twice \
         the size it is shown at, for sharp screens).\n",
    );
    for image in images {
        let resized = crate::thumbnail::thumbnail_url(&image.path, 1200, 1200).await;
        text.push_str(&format!(
            "\n- {}\n  address: {}\n  size: {}\n  description: {}\n  resized: {}\n",
            if image.name.is_empty() {
                "(unnamed)"
            } else {
                &image.name
            },
            image.path,
            image.size().unwrap_or_else(|| "unknown".to_string()),
            if image.alt.is_empty() {
                "(none yet: ask the editor what it shows)"
            } else {
                &image.alt
            },
            resized,
        ));
    }
    Ok(text)
}

async fn list_pages() -> Result<String, Error> {
    let pages = EditorPage::all().await?;
    if pages.is_empty() {
        return Ok("There are no pages yet. create_page makes one.".to_string());
    }

    let mut text = String::new();
    for (entity, page) in pages {
        text.push_str(&format!(
            "- {} \"{}\": {}; version {}, saved {} through {}\n",
            entity.canonical_path(),
            page.head.title,
            status(entity.publish(), &page),
            page.head.revision_id,
            day(&page.head),
            page.head.via,
        ));
    }
    Ok(text)
}

/// Whether a page is published, and whether its draft is.
fn status(published: bool, page: &EditorPage) -> &'static str {
    match (published, page.has_unpublished_changes()) {
        (false, _) => "not published",
        (true, true) => "published, with changes not yet published",
        (true, false) => "published",
    }
}

fn day(revision: &Revision) -> String {
    revision
        .saved()
        .to_string()
        .get(..16)
        .unwrap_or_default()
        .replace('T', " ")
}

#[derive(Deserialize)]
struct GetArgs {
    slug: String,
    /// "draft" (the default), "published", or a version id.
    version: Option<String>,
}

async fn get_page(args: GetArgs) -> Result<String, Error> {
    let slug = args.slug.trim().trim_matches('/');
    let (entity, page) = EditorPage::at(slug)
        .await?
        .ok_or_else(|| anyhow!("{}", edit::Refusal::NoPage(slug.to_string())))?;

    let revision = match args.version.as_deref().unwrap_or("draft") {
        "draft" => page.head.clone(),
        "published" => page
            .live
            .clone()
            .ok_or_else(|| anyhow!("/{slug} has never been published."))?,
        id => Revision::load(id.parse().map_err(|_| anyhow!("{id} is not a version."))?)
            .await?
            .filter(|revision| revision.page_id == page.page_id)
            .ok_or_else(|| anyhow!("/{slug} has no version {id}."))?,
    };

    Ok(format!(
        "Page {path}: {status}.\n\
         Current version (the base_version for a change): {head}\n\
         Published version: {live}\n\
         This is version {shown}, saved {saved} through {via}.\n\
         Draft preview (for the editor, signed in): {url}?draft\n\
         Address: {url}\n\
         \n\
         {details}\n\
         HTML:\n\
         ```html\n{html}\n```\n",
        path = entity.canonical_path(),
        status = status(entity.publish(), &page),
        head = page.head.revision_id,
        live = page
            .live
            .as_ref()
            .map_or("none".to_string(), |live| live.revision_id.to_string()),
        shown = revision.revision_id,
        saved = day(&revision),
        via = revision.via,
        url = format!("https://{DOMAIN}{}", entity.canonical_path()),
        details = details(&revision),
        html = revision.html,
    ))
}

/// A revision's details, as the tools take them.
fn details(revision: &Revision) -> String {
    let optional = |value: &Option<String>| value.clone().unwrap_or_else(|| "(none)".into());
    format!(
        "Details:\n\
         - title: {}\n\
         - description: {}\n\
         - image: {}\n\
         - image_alt: {}\n\
         - page_type: {}\n\
         - indexable: {}\n\
         - author: {}\n",
        revision.title,
        if revision.description.is_empty() {
            "(none)"
        } else {
            &revision.description
        },
        optional(&revision.image),
        optional(&revision.image_alt),
        revision.page_type.name(),
        revision.indexable,
        optional(&revision.author),
    )
}

/// The details a change may set; each one left out stays as it is.
#[derive(Deserialize, Default)]
pub(crate) struct Details {
    title: Option<String>,
    description: Option<String>,
    /// Empty to take the picture away.
    image: Option<String>,
    image_alt: Option<String>,
    page_type: Option<String>,
    indexable: Option<bool>,
    author: Option<String>,
}

impl Details {
    /// `content` with these details set.
    pub(crate) fn applied_to(self, mut content: Content) -> Result<Content, Error> {
        let cleared = |value: String| Some(value).filter(|value| !value.trim().is_empty());

        if let Some(title) = self.title {
            content.title = title;
        }
        if let Some(description) = self.description {
            content.description = description;
        }
        if let Some(image) = self.image {
            content.image = cleared(image);
        }
        if let Some(image_alt) = self.image_alt {
            content.image_alt = cleared(image_alt);
        }
        if let Some(page_type) = self.page_type {
            content.page_type = page_type.parse().map_err(|_| {
                anyhow!(
                    "{page_type} is not a page type. The types are: {}.",
                    PageType::iter()
                        .map(PageType::name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        }
        if let Some(indexable) = self.indexable {
            content.indexable = indexable;
        }
        if let Some(author) = self.author {
            content.author = cleared(author);
        }
        Ok(content)
    }
}

#[derive(Deserialize)]
struct CreateArgs {
    slug: String,
    html: String,
    #[serde(flatten)]
    details: Details,
    note: Option<String>,
}

async fn create_page(args: CreateArgs, caller: &Caller) -> Result<String, Error> {
    let content = args.details.applied_to(Content::new(args.html))?;

    report(edit::create(&args.slug, content, &caller.author(), args.note).await)
}

#[derive(Deserialize)]
struct Replacement {
    old_text: String,
    new_text: String,
}

#[derive(Deserialize)]
struct EditArgs {
    slug: String,
    base_version: Ulid,
    #[serde(default)]
    edits: Vec<Replacement>,
    #[serde(flatten)]
    details: Details,
    note: Option<String>,
}

async fn edit_page(args: EditArgs, caller: &Caller) -> Result<String, Error> {
    let (_, page) = current(&args.slug).await?;
    let mut content = args.details.applied_to(Content::from(&page.head))?;
    content.html = replaced(&content.html, &args.edits)?;

    report(
        edit::update(
            &args.slug,
            args.base_version,
            content,
            &caller.author(),
            args.note,
        )
        .await,
    )
}

/// `html` with each of `edits` made in turn, each of whose old text must
/// occur exactly once in the text as it stands when it is made.
fn replaced(html: &str, edits: &[Replacement]) -> Result<String, Error> {
    let mut html = html.to_string();
    for (number, edit) in edits.iter().enumerate() {
        let number = number + 1;
        match html.matches(edit.old_text.as_str()).count() {
            _ if edit.old_text.is_empty() => {
                bail!("Edit {number} has no old_text. Nothing was saved.")
            }
            1 => html = html.replacen(&edit.old_text, &edit.new_text, 1),
            0 => bail!(
                "Edit {number}'s old_text is not in the page. Nothing was saved. Get the page \
                 again and copy the text exactly."
            ),
            many => bail!(
                "Edit {number}'s old_text is in the page {many} times. Nothing was saved. \
                 Include more of the text around it, so that it is found once."
            ),
        }
    }
    Ok(html)
}

#[derive(Deserialize)]
struct ReplaceArgs {
    slug: String,
    base_version: Ulid,
    html: String,
    #[serde(flatten)]
    details: Details,
    note: Option<String>,
}

async fn replace_page(args: ReplaceArgs, caller: &Caller) -> Result<String, Error> {
    let (_, page) = current(&args.slug).await?;
    let mut content = args.details.applied_to(Content::from(&page.head))?;
    content.html = args.html;

    report(
        edit::update(
            &args.slug,
            args.base_version,
            content,
            &caller.author(),
            args.note,
        )
        .await,
    )
}

/// The page at `slug`, or why there is none.
async fn current(slug: &str) -> Result<(crate::entity::Entity, EditorPage), Error> {
    let slug = slug.trim().trim_matches('/');
    EditorPage::at(slug)
        .await?
        .ok_or_else(|| anyhow!("{}", edit::Refusal::NoPage(slug.to_string())))
}

#[derive(Deserialize)]
struct SlugArgs {
    slug: String,
}

#[derive(Deserialize)]
struct VersionedArgs {
    slug: String,
    base_version: Ulid,
}

#[derive(Deserialize)]
struct RenameArgs {
    slug: String,
    new_slug: String,
}

#[derive(Deserialize)]
struct RestoreArgs {
    slug: String,
    base_version: Ulid,
    version: Ulid,
    note: Option<String>,
}

async fn list_revisions(args: SlugArgs) -> Result<String, Error> {
    let (_, page) = current(&args.slug).await?;
    let live = page.live.as_ref().map(|live| live.revision_id);

    let mut text = String::new();
    for revision in page.history().await? {
        let mut marks = Vec::new();
        if revision.revision_id == page.head.revision_id {
            marks.push("current");
        }
        if Some(revision.revision_id) == live {
            marks.push("published");
        }
        text.push_str(&format!(
            "- {}{}: {} \"{}\", through {}{}\n",
            revision.revision_id,
            if marks.is_empty() {
                String::new()
            } else {
                format!(" ({})", marks.join(", "))
            },
            revision
                .saved
                .to_string()
                .get(..16)
                .unwrap_or_default()
                .replace('T', " "),
            revision.title,
            revision.via,
            revision
                .note
                .as_ref()
                .map(|note| format!(": {note}"))
                .unwrap_or_default(),
        ));
    }
    Ok(text)
}

/// What a change did, or why it was not made, as the assistant is told.
pub(crate) fn report(outcome: Result<Done, edit::Refusal>) -> Result<String, Error> {
    let done = outcome.map_err(|refusal| anyhow!("{refusal}"))?;
    let url = format!("https://{DOMAIN}/{}", done.slug);

    let mut text = if done.saved {
        format!(
            "Saved /{}. It is now at version {} (the base_version for your next change).\n",
            done.slug, done.page.head.revision_id
        )
    } else {
        format!(
            "/{} is at version {} (the base_version for your next change).\n",
            done.slug, done.page.head.revision_id
        )
    };
    text.push_str(&format!(
        "Status: {}.\n",
        status(done.published, &done.page)
    ));
    if done.published && !done.page.has_unpublished_changes() {
        text.push_str(&format!("Visitors see it at {url}\n"));
    } else {
        text.push_str(&format!(
            "The editor can preview the draft at {url}?draft (signed in to SciStarter).\n"
        ));
    }
    if !done.advice.is_empty() {
        text.push_str("\nWorth improving:\n");
        for advice in &done.advice {
            text.push_str(&format!("- {advice}\n"));
        }
    }
    Ok(text)
}

/// The details' schema, shared by the tools that set them.
pub(crate) fn details_schema() -> serde_json::Map<String, Value> {
    let page_types: Vec<&str> = PageType::iter().map(PageType::name).collect();
    let page_type_help: Vec<String> = PageType::iter()
        .map(|page_type| format!("{}: {}", page_type.name(), page_type.description()))
        .collect();

    json!({
        "title": {"type": "string", "description": "What the page is, under 60 characters, without \"SciStarter\"."},
        "description": {"type": "string", "description": "One or two sentences on what the page offers, 50 to 160 characters, for search engines and link previews."},
        "image": {"type": "string", "description": "The picture shown when the page is shared: an address from list_images. Empty to have none."},
        "image_alt": {"type": "string", "description": "What that picture shows."},
        "page_type": {"type": "string", "enum": page_types, "description": format!("The kind of page, for search engines. {}", page_type_help.join("; "))},
        "indexable": {"type": "boolean", "description": "False keeps the page out of search engines and the site's search. Default true."},
        "author": {"type": "string", "description": "Who wrote an article."},
    })
    .as_object()
    .cloned()
    .unwrap_or_default()
}

fn schema(properties: Value, required: &[&str], with_details: bool) -> Value {
    let mut properties = properties.as_object().cloned().unwrap_or_default();
    if with_details {
        properties.extend(details_schema());
    }
    json!({"type": "object", "properties": properties, "required": required})
}

fn tool_definitions() -> Vec<Value> {
    let slug = json!({"type": "string", "description": "The page's address on the site, such as library-kits or training/faq."});
    let base_version = json!({"type": "string", "description": "The page's current version, as get_page or your last change gave it. A change to a page that has changed since is refused."});
    let note = json!({"type": "string", "description": "What the change is, in a few words, for the page's history."});

    vec![
        json!({
            "name": "read_design_guide",
            "description": "Read the design guide. With no topic: how to write SciStarter pages, and the guide's topics. With a topic: that part of the guide, with the HTML of its examples.",
            "inputSchema": schema(json!({"topic": {"type": "string", "description": "A topic's name, such as design-guide or buttons."}}), &[], false),
        }),
        json!({
            "name": "list_widgets",
            "description": "List the widgets: parts of a page drawn from the site's data each time it is shown, with the parameters each takes.",
            "inputSchema": schema(json!({}), &[], false),
        }),
        json!({
            "name": "list_images",
            "description": "List the pictures in the editors' image library, with each one's address, size and description. Only these may be shown on a page.",
            "inputSchema": schema(json!({"search": {"type": "string", "description": "Words in the picture's name or description."}}), &[], false),
        }),
        json!({
            "name": "list_pages",
            "description": "List the editors' pages, with whether each is published and its current version.",
            "inputSchema": schema(json!({}), &[], false),
        }),
        json!({
            "name": "get_page",
            "description": "Get a page's HTML and details, its current version, and its preview address.",
            "inputSchema": schema(json!({"slug": slug, "version": {"type": "string", "description": "\"draft\" (the default), \"published\", or a version from list_revisions."}}), &["slug"], false),
        }),
        json!({
            "name": "create_page",
            "description": "Make a new page, as an unpublished draft. The page is checked first, and refused with everything that must be put right; otherwise it is saved with advice on improving it.",
            "inputSchema": schema(json!({"slug": slug, "html": {"type": "string", "description": "The page's body as HTML."}, "note": note}), &["slug", "title", "html"], true),
        }),
        json!({
            "name": "edit_page",
            "description": "Change part of a page's draft: replace text in its HTML, each old_text exactly as it is in the page and found once, and/or change its details. What is not given stays as it is.",
            "inputSchema": schema(json!({
                "slug": slug,
                "base_version": base_version,
                "edits": {"type": "array", "items": {"type": "object", "properties": {"old_text": {"type": "string"}, "new_text": {"type": "string"}}, "required": ["old_text", "new_text"]}, "description": "The replacements, made in order."},
                "note": note,
            }), &["slug", "base_version"], true),
        }),
        json!({
            "name": "replace_page",
            "description": "Replace a page's draft HTML whole, and optionally its details.",
            "inputSchema": schema(json!({"slug": slug, "base_version": base_version, "html": {"type": "string", "description": "The page's body as HTML."}, "note": note}), &["slug", "base_version", "html"], true),
        }),
        json!({
            "name": "publish_page",
            "description": "Publish a page's current draft, so visitors see it. Only when the editor asks.",
            "inputSchema": schema(json!({"slug": slug, "base_version": base_version}), &["slug", "base_version"], false),
        }),
        json!({
            "name": "unpublish_page",
            "description": "Stop showing a page to visitors. It keeps its address and its drafts.",
            "inputSchema": schema(json!({"slug": slug}), &["slug"], false),
        }),
        json!({
            "name": "discard_draft",
            "description": "Drop the changes made since a page was published, going back to the published version.",
            "inputSchema": schema(json!({"slug": slug, "base_version": base_version}), &["slug", "base_version"], false),
        }),
        json!({
            "name": "rename_page",
            "description": "Move a page to a new address. Its old address leads to the new one.",
            "inputSchema": schema(json!({"slug": slug, "new_slug": {"type": "string", "description": "The new address."}}), &["slug", "new_slug"], false),
        }),
        json!({
            "name": "list_revisions",
            "description": "List a page's versions, newest first, marking the current and the published one.",
            "inputSchema": schema(json!({"slug": slug}), &["slug"], false),
        }),
        json!({
            "name": "restore_revision",
            "description": "Bring back an earlier version of a page, as its new draft.",
            "inputSchema": schema(json!({"slug": slug, "base_version": base_version, "version": {"type": "string", "description": "The version to bring back, from list_revisions."}, "note": note}), &["slug", "base_version", "version"], false),
        }),
    ]
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn every_tool_is_a_valid_mcp_tool_with_a_handler() {
        let tools = server::tools_from_json(tool_definitions());

        check!(tools.len() == 14);
        for tool in &tools {
            check!(
                tool.description
                    .as_deref()
                    .is_some_and(|text| !text.is_empty())
            );
        }
    }

    #[test]
    fn edits_find_their_text_once() {
        let edit = |old: &str, new: &str| Replacement {
            old_text: old.into(),
            new_text: new.into(),
        };

        check!(
            replaced(
                "<p>a</p><p>b</p>",
                &[edit("<p>a", "<p>A"), edit("b<", "B<")]
            )
            .unwrap()
                == "<p>A</p><p>B</p>"
        );
        check!(
            replaced("<p>a</p><p>a</p>", &[edit("<p>a", "x")])
                .unwrap_err()
                .to_string()
                .contains("2 times")
        );
        check!(
            replaced("<p>a</p>", &[edit("z", "x")])
                .unwrap_err()
                .to_string()
                .contains("not in the page")
        );
        check!(replaced("<p>a</p>", &[edit("", "x")]).is_err());
    }

    #[test]
    fn details_left_out_stay_and_empty_ones_clear() {
        let content = Content {
            title: "Kits".into(),
            description: "Borrow one.".into(),
            image: Some("/-uploaded/x".into()),
            image_alt: Some("A kit".into()),
            page_type: PageType::WebPage,
            indexable: true,
            author: None,
            html: String::new(),
        };
        let details = Details {
            image: Some(String::new()),
            page_type: Some("faq_page".into()),
            ..Details::default()
        };

        let changed = details.applied_to(content).unwrap();
        check!(changed.title == "Kits");
        check!(changed.image.is_none());
        check!(changed.image_alt.as_deref() == Some("A kit"));
        check!(changed.page_type == PageType::FaqPage);

        let wrong = Details {
            page_type: Some("blog".into()),
            ..Details::default()
        };
        check!(
            wrong
                .applied_to(changed)
                .unwrap_err()
                .to_string()
                .contains("faq_page")
        );
    }
}
