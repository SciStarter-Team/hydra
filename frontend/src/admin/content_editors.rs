//! `/-admin/content-editors`: who may edit the site's pages through an AI
//! assistant ([`crate::editor`]). Staff name editors one by one; being staff
//! is not enough.

use common::{
    message::user::{UserByEmailRequest, UserByEmailResponse, UserEmailInfo, UserEmailInfoRequest},
    service::request,
    ulid::AsUlid,
};
use poem::{
    Endpoint, Route, delete, get, handler,
    web::{Form, Html, Path},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    component::{AdminLayout, Component},
    editor::grant::ContentEditor,
    middleware::authorization::Authenticated,
    oauth2::{grants, resource::EDITOR_MCP},
    peering::LoadStorePeered,
};

pub fn routes() -> impl Endpoint {
    Route::new()
        .at("/", get(list).post(grant))
        .at("/:user_id", delete(withdraw))
}

/// An editor as the page lists them.
pub struct Listed {
    pub user_id: Ulid,
    pub name: String,
    pub email: String,
    pub granted: String,
    pub granted_by: String,
}

#[derive(TemplateOnce)]
#[template(path = "admin/content_editors.stpl.html")]
struct Page {
    editors: Vec<Listed>,
    problem: Option<String>,
}

/// The part of the page that changes when an editor is named.
#[derive(TemplateOnce)]
#[template(path = "admin/content_editors_list.stpl.html")]
pub struct EditorList {
    pub editors: Vec<Listed>,
    pub problem: Option<String>,
}

async fn person(user_id: Ulid) -> (String, String) {
    match request::<UserEmailInfo>("user.info.email_info", UserEmailInfoRequest { user_id }).await {
        Ok(info) => {
            let name = format!("{} {}", info.first_name, info.last_name)
                .trim()
                .to_string();
            let name = if name.is_empty() { info.handle } else { name };
            (name, info.primary_email)
        }
        Err(error) => {
            tracing::warn!(%user_id, "Could not look up a content editor: {error}");
            (user_id.to_string(), String::new())
        }
    }
}

async fn editors() -> Result<Vec<Listed>, anyhow::Error> {
    let mut listed = Vec::new();
    for editor in ContentEditor::all().await? {
        let (name, email) = person(editor.user_id).await;
        let (granted_by, _) = person(editor.granted_by).await;
        listed.push(Listed {
            user_id: editor.user_id,
            name,
            email,
            granted: editor
                .granted
                .to_string()
                .get(..10)
                .unwrap_or_default()
                .to_string(),
            granted_by,
        });
    }
    Ok(listed)
}

#[handler]
async fn list(Authenticated(user): Authenticated) -> Result<poem::Response, anyhow::Error> {
    let content = Page {
        editors: editors().await?,
        problem: None,
    };
    let prepared = AdminLayout::new("Content Editors", content)
        .with_sidebar_active("content-editors")
        .prepare(user)
        .await?;

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(prepared.render_once()?))
}

#[derive(Deserialize)]
struct Naming {
    email: String,
}

/// Make the account with the given address an editor; the list, as it now
/// stands.
#[handler]
async fn grant(
    Authenticated(user): Authenticated,
    Form(naming): Form<Naming>,
) -> Result<Html<String>, anyhow::Error> {
    let staff = user.ok_or_else(|| anyhow::anyhow!("Authentication required"))?;
    let email = naming.email.trim();

    let found: UserByEmailResponse = request(
        "user.search.by_email",
        UserByEmailRequest {
            email: email.to_string(),
        },
    )
    .await?;
    let problem = match found.user_id.as_deref().map(|id| id.as_ulid()) {
        Some(Ok(user_id)) => {
            if !ContentEditor::is_editor(user_id).await? {
                ContentEditor::new(user_id, staff.user_id).store().await?;
            }
            None
        }
        _ => Some(format!("No account has the address {email}.")),
    };

    Ok(Html(
        EditorList {
            editors: editors().await?,
            problem,
        }
        .render_once()?,
    ))
}

/// Stop someone being an editor, disconnecting every assistant they
/// connected to edit pages.
#[handler]
async fn withdraw(Path(user_id): Path<Ulid>) -> Result<Html<String>, anyhow::Error> {
    ContentEditor::delete(user_id).await?;
    grants::revoke(user_id, None, Some(&EDITOR_MCP.url())).await?;

    Ok(Html(
        EditorList {
            editors: editors().await?,
            problem: None,
        }
        .render_once()?,
    ))
}
