//! The Simple page editor: pages written in Quill, kept as `Wysiwyg`
//! [`PageContent`]. Retired with the page builder, and built only with the
//! `page-builder` feature; the pages it made still render without it.

use poem::{
    Endpoint, Route, get, handler,
    web::{Form, Path, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use super::{PageContentWrapper, UpdatePageContentForm};
use crate::component::{AdminLayout, Component};
use crate::middleware::authorization::Authenticated;
use crate::pagecontent::{PageContent, PageContentKind};
use crate::peering::LoadStorePeered;
use common::shared::db;

pub fn routes() -> impl Endpoint {
    Route::new()
        .at("/", get(wysiwyg_list))
        .at("/search", get(wysiwyg_search))
        .at("/new", get(wysiwyg_new))
}

/// The editing routes for one Simple page, at
/// `/-admin/pagecontent/:kind/:id`.
pub fn pagecontent_route() -> impl Endpoint {
    get(pagecontent_edit)
        .put(pagecontent_update)
        .delete(pagecontent_delete)
}

/// The list of Simple pages, as it now stands, for an out-of-band refresh.
pub(super) async fn refreshed_list() -> Result<String, anyhow::Error> {
    wysiwyg_search_impl(&WysiwygSearchQuery {
        search: None,
        page: Some(1),
        per_page: Some(25),
    })
    .await
}

/// The form for a new Simple page, saying what went wrong.
pub(super) fn new_form(error_message: Option<String>) -> Result<String, anyhow::Error> {
    Ok(NewWysiwygForm {
        title: "Create New Simple Page".to_string(),
        error_message,
    }
    .render_once()?)
}

#[derive(Debug, Clone)]
struct WysiwygListItem {
    id: Ulid,
    name: String,
    excerpt: String,
    created_at: String,
}

#[derive(Deserialize)]
struct WysiwygSearchQuery {
    search: Option<String>,
    page: Option<usize>,
    per_page: Option<usize>,
}

#[derive(TemplateOnce)]
#[template(path = "admin/wysiwyg_content.stpl.html")]
struct WysiwygContentTemplate {
    items: Vec<WysiwygListItem>,
    search_query: Option<String>,
    page: usize,
    per_page: usize,
    total_count: usize,
}

#[derive(TemplateOnce)]
#[template(path = "admin/modals/new_wysiwyg.stpl.html")]
struct NewWysiwygForm {
    title: String,
    error_message: Option<String>,
}

#[derive(TemplateOnce)]
#[template(path = "admin/pages/edit_wysiwyg.stpl.html")]
struct EditWysiwygPage {
    id: Ulid,
    kind: PageContentKind,
    name: String,
    content: String,
    error_message: Option<String>,
}

#[handler]
async fn wysiwyg_list(
    Authenticated(user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let user_info = user_info.ok_or_else(|| anyhow::anyhow!("User not authenticated"))?;

    let search_results = wysiwyg_search_impl(&WysiwygSearchQuery {
        search: None,
        page: Some(1),
        per_page: Some(25),
    })
    .await?;

    let content = format!(r#"<div id="wysiwyg-content">{}</div>"#, search_results);

    let page = PageContentWrapper {
        title: "Simple Pages".to_string(),
        new_endpoint: "/-admin/wysiwyg/new".to_string(),
        content,
    };

    let prepared = AdminLayout::new("Simple Content", page)
        .with_sidebar_active("wysiwyg")
        .with_breadcrumb("Simple Pages", None)
        .with_quill()
        .prepare(Some(user_info))
        .await?;

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(prepared.render_once()?))
}

async fn wysiwyg_search_impl(query: &WysiwygSearchQuery) -> Result<String, anyhow::Error> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(25).clamp(10, 100);
    let offset = ((page - 1) * per_page) as i64;
    let per_page = per_page as i64;

    let search_pattern = query.search.as_ref().map(|s| format!("%{}%", s));
    let kind = "Wysiwyg";

    struct QueryRow {
        pagecontent_id: String,
        name: String,
        content: Vec<u8>,
    }

    let items: Vec<QueryRow> = if let Some(ref pattern) = search_pattern {
        sqlx::query_as!(
            QueryRow,
            r#"SELECT pagecontent_id, name, content FROM pagecontent
               WHERE kind = ? AND name LIKE ?
               ORDER BY pagecontent_id DESC
               LIMIT ? OFFSET ?"#,
            kind,
            pattern,
            per_page,
            offset
        )
        .fetch_all(db())
        .await?
    } else {
        sqlx::query_as!(
            QueryRow,
            r#"SELECT pagecontent_id, name, content FROM pagecontent
               WHERE kind = ?
               ORDER BY pagecontent_id DESC
               LIMIT ? OFFSET ?"#,
            kind,
            per_page,
            offset
        )
        .fetch_all(db())
        .await?
    };

    let total_count = if let Some(ref pattern) = search_pattern {
        sqlx::query_scalar!(
            r#"SELECT COUNT(*) as "count: i64" FROM pagecontent WHERE kind = 'Wysiwyg' AND name LIKE ?"#,
            pattern
        )
        .fetch_one(db())
        .await? as usize
    } else {
        sqlx::query_scalar!(
            r#"SELECT COUNT(*) as "count: i64" FROM pagecontent WHERE kind = 'Wysiwyg'"#
        )
        .fetch_one(db())
        .await? as usize
    };

    let items = items
        .into_iter()
        .map(|row| {
            let id: Ulid = row.pagecontent_id.parse().unwrap_or(Ulid::nil());
            let timestamp = jiff::Timestamp::from_millisecond(id.timestamp_ms() as i64).unwrap();
            let created_at = timestamp.strftime("%Y-%m-%d %H:%M").to_string();

            // Extract text excerpt from Delta JSON
            let excerpt = if let Ok(content_str) = std::str::from_utf8(&row.content) {
                common::quill::delta_to_excerpt(content_str, 100)
            } else {
                String::new()
            };

            WysiwygListItem {
                id,
                name: row.name,
                excerpt,
                created_at,
            }
        })
        .collect();

    let content = WysiwygContentTemplate {
        items,
        search_query: query.search.clone(),
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(25).clamp(10, 100),
        total_count,
    };

    Ok(content.render_once()?)
}

#[handler]
async fn wysiwyg_search(
    Query(query): Query<WysiwygSearchQuery>,
    Authenticated(_user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let html = wysiwyg_search_impl(&query).await?;

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(html))
}

#[handler]
async fn wysiwyg_new(
    Authenticated(_user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let form = NewWysiwygForm {
        title: "Create New Simple Page".to_string(),
        error_message: None,
    };

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(form.render_once()?))
}

#[handler]
async fn pagecontent_edit(
    Path((kind_str, id_str)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let kind: PageContentKind = kind_str.parse()?;
    let id: Ulid = id_str.parse()?;

    let pagecontent = PageContent::load((kind, id)).await?;

    let content = EditWysiwygPage {
        id,
        kind,
        name: pagecontent.name().to_string(),
        content: pagecontent.as_utf8()?.to_string(),
        error_message: None,
    };

    let prepared = AdminLayout::new("Edit Simple Page", content)
        .with_sidebar_active("wysiwyg")
        .with_breadcrumb("Simple Pages", Some("/-admin/wysiwyg"))
        .with_breadcrumb("Edit", None)
        .with_quill()
        .prepare(user_info)
        .await?;

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(prepared.render_once()?))
}

#[handler]
async fn pagecontent_update(
    Path((kind_str, id_str)): Path<(String, String)>,
    Form(form): Form<UpdatePageContentForm>,
    Authenticated(user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let kind: PageContentKind = kind_str.parse()?;
    let id: Ulid = id_str.parse()?;

    // Validate
    if form.name.trim().is_empty() {
        let content = EditWysiwygPage {
            id,
            kind,
            name: form.name,
            content: form.content,
            error_message: Some("Name is required".to_string()),
        };

        let prepared = AdminLayout::new("Edit Simple Page", content)
            .with_sidebar_active("wysiwyg")
            .with_breadcrumb("Simple Pages", Some("/-admin/wysiwyg"))
            .with_breadcrumb("Edit", None)
            .with_quill()
            .prepare(user_info)
            .await?;

        return Ok(poem::Response::builder()
            .content_type("text/html")
            .body(prepared.render_once()?));
    }

    // Update
    let mut pagecontent = PageContent::load((kind, id)).await?;
    pagecontent.set_name(form.name.clone());
    pagecontent.clear();
    pagecontent.extend_from_slice(form.content.as_bytes());
    pagecontent.store().await?;

    // Log the activity
    if let Some(user_info) = &user_info {
        common::service::log_activity(
            None,
            "pagecontent-update",
            user_info.user_id,
            id,
            format!("kind={:?} name={}", kind, form.name),
        )
        .await?;
    }

    // Redirect back to list page
    Ok(poem::Response::builder()
        .status(poem::http::StatusCode::SEE_OTHER)
        .header("Location", "/-admin/wysiwyg")
        .finish())
}

#[handler]
async fn pagecontent_delete(
    Path((kind_str, id_str)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> Result<poem::Response, anyhow::Error> {
    let kind: PageContentKind = kind_str.parse()?;
    let id: Ulid = id_str.parse()?;
    let id_string = id.to_string();
    let kind_string = kind.as_ref();

    sqlx::query!(
        r#"DELETE FROM pagecontent WHERE pagecontent_id = ? AND kind = ?"#,
        id_string,
        kind_string,
    )
    .execute(db())
    .await?;

    // Log the activity
    if let Some(user_info) = &user_info {
        common::service::log_activity(
            None,
            "pagecontent-delete",
            user_info.user_id,
            id,
            format!("kind={:?}", kind),
        )
        .await?;
    }

    // Check if there are any items left
    let exists: bool = sqlx::query_scalar!(
        r#"SELECT EXISTS(SELECT 1 FROM pagecontent WHERE kind = ?) as "exists: bool""#,
        kind_string
    )
    .fetch_one(db())
    .await?;

    let html = if !exists {
        // If no items left, return OOB swap with empty state
        let content = wysiwyg_search_impl(&WysiwygSearchQuery {
            search: None,
            page: Some(1),
            per_page: Some(25),
        })
        .await?;
        format!(
            r#"<div id="wysiwyg-content" hx-swap-oob="innerHTML">{}</div>"#,
            content
        )
    } else {
        // Otherwise just return empty to remove the row
        String::new()
    };

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(html))
}
