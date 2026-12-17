//! `/-editor`: the content editors' own pages. How to connect an assistant,
//! the pages there are, the assistants an editor has connected (and
//! disconnecting them), and the image library.

use std::sync::Arc;

use anyhow::Error;
use common::message::user::BasicInfo;
use poem::{
    Endpoint, IntoResponse, Response, Route, delete, get, handler,
    http::StatusCode,
    web::{Form, Html, Multipart, Path, Query, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use super::{
    grant::ContentEditor,
    images::{self, EditorImage},
    page::EditorPage,
};
use crate::{
    component::{Component, Head, StandardLayout},
    entity::Entity,
    indexing::Directive,
    middleware::authorization::Authenticated,
    oauth2::{grants, resource::EDITOR_MCP},
    peering::LoadStorePeered,
    upload::Upload,
};

/// Where the area is.
pub const PATH: &str = "/-editor";

pub fn routes() -> impl Endpoint {
    Route::new()
        .at("/", get(hub))
        .at("/assistants", get(assistants).delete(disconnect))
        .at("/images", get(library).post(upload_images))
        .at(
            "/images/:image_id",
            delete(retire_image).put(describe_image),
        )
}

/// Someone signed in, and whether they are an editor.
enum Visitor {
    Editor(Arc<BasicInfo>),
    NotEditor(Arc<BasicInfo>),
}

/// Who is asking for `path`, or the response sending them to sign in first.
async fn visitor(user: Option<Arc<BasicInfo>>, path: &str) -> Result<Visitor, Response> {
    let Some(user) = user else {
        return Err(
            Redirect::see_other(format!("/login?next={}", urlencoding::encode(path)))
                .into_response(),
        );
    };
    match ContentEditor::is_editor(user.user_id).await {
        Ok(true) => Ok(Visitor::Editor(user)),
        Ok(false) => Ok(Visitor::NotEditor(user)),
        Err(error) => Err(poem::Error::from(error).into_response()),
    }
}

/// The editor asking for `path`, or the response turning anyone else away.
async fn editor(user: Option<Arc<BasicInfo>>, path: &str) -> Result<Arc<BasicInfo>, Response> {
    match visitor(user, path).await? {
        Visitor::Editor(user) => Ok(user),
        Visitor::NotEditor(_) => Err(Redirect::see_other(PATH).into_response()),
    }
}

/// A whole page of the area: `content` under `title`.
async fn page<C: TemplateOnce>(
    title: &str,
    path: &str,
    content: C,
    user: Arc<BasicInfo>,
) -> Result<Response, Error> {
    let layout = StandardLayout::new(path.to_string(), content)
        .prepare(Some(user))
        .await?;
    let html = AreaPage {
        head: Head::default().prepare(None).await?,
        layout,
        title: title.to_string(),
    }
    .render_once()?;
    // The editors' own area, not a page for search engines.
    Ok(Directive::NoIndex.declared_on(Html(html).into_response()))
}

#[derive(TemplateOnce)]
#[template(path = "editor/page.stpl.html")]
struct AreaPage<C: TemplateOnce> {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<C> as Component>::Prepared,
    title: String,
}

/// A page as the hub lists it.
struct ListedPage {
    path: String,
    title: String,
    status: &'static str,
    preview: String,
}

#[derive(TemplateOnce)]
#[template(path = "editor/hub.stpl.html")]
struct Hub {
    editor: bool,
    is_staff: bool,
    server: String,
    pages: Vec<ListedPage>,
    assistants: usize,
    images: usize,
}

#[handler]
async fn hub(Authenticated(user): Authenticated) -> Result<Response, Error> {
    let (user, editor) = match visitor(user, PATH).await {
        Ok(Visitor::Editor(user)) => (user, true),
        Ok(Visitor::NotEditor(user)) => (user, false),
        Err(response) => return Ok(response),
    };

    let (pages, connected, pictures) = if editor {
        let pages = EditorPage::all()
            .await?
            .into_iter()
            .map(|(entity, page)| listed(&entity, &page))
            .collect();
        let connected = grants::of_user(user.user_id, Some(&EDITOR_MCP.url()))
            .await?
            .len();
        let pictures = EditorImage::listed(None).await?.len();
        (pages, connected, pictures)
    } else {
        (Vec::new(), 0, 0)
    };

    page(
        "Editing pages",
        PATH,
        Hub {
            editor,
            is_staff: user.is_staff,
            server: EDITOR_MCP.url(),
            pages,
            assistants: connected,
            images: pictures,
        },
        user,
    )
    .await
}

fn listed(entity: &Entity, page: &EditorPage) -> ListedPage {
    let path = entity.canonical_path();
    ListedPage {
        title: page.head.title.clone(),
        status: match (entity.publish(), page.has_unpublished_changes()) {
            (false, _) => "Not published",
            (true, true) => "Published, with unpublished changes",
            (true, false) => "Published",
        },
        preview: format!("{path}?draft"),
        path,
    }
}

/// An assistant as the editor sees it.
struct Assistant {
    client_id: String,
    name: String,
    home: Option<String>,
    since: String,
}

#[derive(TemplateOnce)]
#[template(path = "editor/assistants.stpl.html")]
struct Assistants {
    assistants: Vec<Assistant>,
}

#[handler]
async fn assistants(Authenticated(user): Authenticated) -> Result<Response, Error> {
    let path = format!("{PATH}/assistants");
    let user = match editor(user, &path).await {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    let assistants = grants::of_user(user.user_id, Some(&EDITOR_MCP.url()))
        .await?
        .into_iter()
        .map(|grant| Assistant {
            home: grant
                .client_uri
                .as_deref()
                .and_then(|uri| url::Url::parse(uri).ok())
                .and_then(|uri| uri.host_str().map(str::to_string)),
            since: grant
                .since
                .to_string()
                .get(..10)
                .unwrap_or_default()
                .to_string(),
            client_id: grant.client_id,
            name: grant.client_name,
        })
        .collect();

    page(
        "Connected assistants",
        &path,
        Assistants { assistants },
        user,
    )
    .await
}

#[derive(Deserialize)]
struct WhichAssistant {
    client: String,
}

/// Disconnect an assistant: it may no longer edit pages until the editor
/// connects it again. The row it was listed in is removed.
#[handler]
async fn disconnect(
    Authenticated(user): Authenticated,
    Query(which): Query<WhichAssistant>,
) -> Result<Response, Error> {
    let user = match editor(user, &format!("{PATH}/assistants")).await {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    grants::revoke(user.user_id, Some(&which.client), Some(&EDITOR_MCP.url())).await?;

    Ok(Html("").into_response())
}

#[derive(TemplateOnce)]
#[template(path = "editor/images.stpl.html")]
struct Library {
    images: Vec<Shown>,
    max_text: usize,
}

#[handler]
async fn library(Authenticated(user): Authenticated) -> Result<Response, Error> {
    let path = format!("{PATH}/images");
    let user = match editor(user, &path).await {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    page(
        "Image library",
        &path,
        Library {
            images: shown(EditorImage::listed(None).await?).await,
            max_text: images::MAX_TEXT_CHARS,
        },
        user,
    )
    .await
}

#[derive(TemplateOnce)]
#[template(path = "editor/image_rows.stpl.html")]
struct ImageRows {
    images: Vec<Shown>,
    problems: Vec<String>,
    max_text: usize,
}

/// Keep the pictures the form carries, and give their rows, for the top of
/// the library, with what went wrong with any that could not be kept.
#[handler]
async fn upload_images(
    Authenticated(user): Authenticated,
    mut multipart: Multipart,
) -> Result<Response, Error> {
    let user = match editor(user, &format!("{PATH}/images")).await {
        Ok(user) => user,
        Err(response) => return Ok(response),
    };

    let mut kept = Vec::new();
    let mut problems = Vec::new();
    while let Some(field) = multipart.next_field().await? {
        if field.name() != Some("files") {
            continue;
        }
        let filename = field.file_name().unwrap_or("A file").to_string();
        if filename.is_empty() {
            continue;
        }
        let outcome = match Upload::read(field).await {
            Ok(upload) => EditorImage::upload(upload, user.user_id).await,
            Err(error) => Err(error),
        };
        match outcome {
            Ok(image) => kept.push(image),
            Err(error) => problems.push(format!(
                "{filename}: {}",
                crate::upload::kind::Refused::of(&error).unwrap_or("it could not be kept")
            )),
        }
    }

    Ok(Html(
        ImageRows {
            images: shown(kept).await,
            problems,
            max_text: images::MAX_TEXT_CHARS,
        }
        .render_once()?,
    )
    .into_response())
}

#[derive(Deserialize)]
struct Description {
    name: String,
    alt: String,
}

/// One picture's row in the library, where it is named and described.
#[derive(TemplateOnce)]
#[template(path = "editor/image_row.stpl.html")]
pub struct ImageRow<'a> {
    pub row: &'a Shown,
    pub problem: Option<String>,
    pub saved: bool,
    pub max_text: usize,
}

/// Name and describe a picture; its row, as it now stands.
#[handler]
async fn describe_image(
    Authenticated(user): Authenticated,
    Path(image_id): Path<Ulid>,
    Form(description): Form<Description>,
) -> Result<Response, Error> {
    if let Err(response) = editor(user, &format!("{PATH}/images")).await {
        return Ok(response);
    }

    let mut image = EditorImage::load(image_id)
        .await
        .map_err(|_| poem::Error::from_status(StatusCode::NOT_FOUND))?;
    let name = description.name.trim().to_string();
    let alt = description.alt.trim().to_string();

    let problem = images::check_text("name", &name)
        .and_then(|()| images::check_text("description", &alt))
        .err();
    let saved = problem.is_none();
    if saved {
        image.name = name;
        image.alt = alt;
        image.store().await?;
    }

    let row = Shown {
        preview: crate::thumbnail::thumbnail_url(&image.path, 240, 240).await,
        image,
    };
    Ok(Html(
        ImageRow {
            row: &row,
            problem,
            saved,
            max_text: images::MAX_TEXT_CHARS,
        }
        .render_once()?,
    )
    .into_response())
}

/// Take a picture out of the library. Pages that show it keep showing it.
#[handler]
async fn retire_image(
    Authenticated(user): Authenticated,
    Path(image_id): Path<Ulid>,
) -> Result<Response, Error> {
    if let Err(response) = editor(user, &format!("{PATH}/images")).await {
        return Ok(response);
    }

    let mut image = EditorImage::load(image_id)
        .await
        .map_err(|_| poem::Error::from_status(StatusCode::NOT_FOUND))?;
    image.retired = true;
    image.store().await?;

    Ok(Html("").into_response())
}

/// A picture as its row shows it, with a small copy from the thumbnail
/// service.
pub struct Shown {
    pub image: EditorImage,
    pub preview: String,
}

async fn shown(images: Vec<EditorImage>) -> Vec<Shown> {
    let mut rows = Vec::with_capacity(images.len());
    for image in images {
        rows.push(Shown {
            preview: crate::thumbnail::thumbnail_url(&image.path, 240, 240).await,
            image,
        });
    }
    rows
}
