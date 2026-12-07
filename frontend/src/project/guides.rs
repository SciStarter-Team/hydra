//! What a project's editors are told about finding participants
//! (Recruitment) and about SciStarter's tools for projects (Tools), as
//! orrery's tabs tell them.

use anyhow::Error;
use common::shared::db;
use poem::{Response, handler, web::Path};
use sailfish::TemplateOnce;

use crate::{
    component::Head,
    entity::{Entity, EntityKind},
    middleware::authorization::Authenticated,
    pagecontent::{PageContent, PageContentKind},
    peering::LoadStorePeered,
    people_finder,
    project::editor_nav::{EditorFrame, EditorPage, Gate, gate},
};

/// The content page Tools shows: what each of the editors' tools is for,
/// the same for every project, which staff edit as content.
const TOOLS_CONTENT: &str = "project-tools";

#[derive(TemplateOnce)]
#[template(path = "pages/project_recruitment.stpl.html")]
struct Recruitment {
    people_finder: &'static str,
}

#[handler]
pub async fn recruitment(
    Path(slug): Path<String>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let here = EditorPage::Recruitment.path(&slug);
    let (user, project_id) = match gate(&slug, &here, user_info).await? {
        Gate::Open {
            user,
            target: project_id,
        } => (user, project_id),
        Gate::Closed(response) => return Ok(response),
    };
    let name = project_name(project_id).await?;

    let content = Recruitment {
        people_finder: people_finder::PATH,
    };
    EditorFrame::of(
        &slug,
        project_id,
        EditorPage::Recruitment,
        "Participant Recruitment",
        name,
        content,
    )
    .await
    .respond(here, Head::default(), user)
    .await
}

#[derive(TemplateOnce)]
#[template(path = "pages/project_tools.stpl.html")]
struct Tools {
    /// The project's number on the old site, which some partners still
    /// know it by.
    legacy_id: Option<i64>,

    /// The `project-tools` content page's HTML.
    content: String,
}

#[handler]
pub async fn tools(
    Path(slug): Path<String>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let here = EditorPage::Tools.path(&slug);
    let (user, project_id) = match gate(&slug, &here, user_info).await? {
        Gate::Open {
            user,
            target: project_id,
        } => (user, project_id),
        Gate::Closed(response) => return Ok(response),
    };

    let project = sqlx::query!(
        r#"SELECT "name" AS "name!", "legacy_id" FROM "projects" WHERE "project_id" = ?"#,
        project_id.to_string(),
    )
    .fetch_one(db())
    .await?;

    let content = Tools {
        legacy_id: project.legacy_id,
        content: tools_content().await?,
    };
    EditorFrame::of(
        &slug,
        project_id,
        EditorPage::Tools,
        "Project Tools",
        project.name,
        content,
    )
    .await
    .respond(here, Head::default(), user)
    .await
}

/// The HTML of the content page Tools shows.
async fn tools_content() -> Result<String, Error> {
    let entity = Entity::load(TOOLS_CONTENT.to_string()).await?;
    let (EntityKind::DressedHtml, Some(id)) = (entity.kind(), entity.target().as_ulid()) else {
        anyhow::bail!("The {TOOLS_CONTENT} entity isn't a dressed HTML page");
    };
    let page = PageContent::load((PageContentKind::DressedHtml, id)).await?;
    Ok(page.as_utf8()?.to_string())
}

/// The name of the project `project_id`.
async fn project_name(project_id: ulid::Ulid) -> Result<String, Error> {
    Ok(sqlx::query_scalar!(
        r#"SELECT "name" AS "name!" FROM "projects" WHERE "project_id" = ?"#,
        project_id.to_string(),
    )
    .fetch_one(db())
    .await?)
}
