//! The tabs a project's editors move between, as orrery's editor frame has
//! them: its page and its edit form, then the pages about the people who
//! take part. They are shown only to those who may edit the project
//! (`edit_access::may_edit`). The project's own pages they link to -- its
//! participants, messages and stats -- are open to exactly them; the People
//! Finder and the Tools page are not the project's, and are open more
//! widely.
//!
//! The project's own editor pages are shown in a frame ([`EditorFrame`]):
//! a head ([`EditorHead`]) of the tabs and the page's title over the
//! project's name, in the look of the project's page, with the page's own
//! content below.

use anyhow::Error;
use common::message::user::BasicInfo;
use poem::{IntoResponse, Response, http::StatusCode, web::Redirect};
use sailfish::TemplateOnce;
use std::sync::Arc;
use ulid::Ulid;

use crate::{
    dashboard::entity_messages,
    edit_access::{self, Editor, Page},
    entity::{Entity, EntityKind},
    hosted_form,
    peering::LoadStorePeered,
    people_finder,
};

/// Whether a request may see one of a project's editor-only pages.
pub enum Gate {
    /// It may: it comes from `user`, who may edit the project `project_id`.
    Open {
        user: Arc<BasicInfo>,
        project_id: Ulid,
    },
    /// It may not, and is answered with this: a visitor who is not signed
    /// in is sent to sign in and come back to `here`, and anyone else is
    /// told there is no such page, rather than that it is closed to them.
    Closed(Response),
}

/// Whether the request for `here`, a page of the project whose slug is
/// `slug`, from `user_info`, may see it.
pub async fn gate(
    slug: &str,
    here: &str,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<Gate, Error> {
    let Some(user) = user_info else {
        let next = format!("/login?next={}", urlencoding::encode(here));
        return Ok(Gate::Closed(Redirect::see_other(next).into_response()));
    };

    let Some(project_id) = project_of(slug).await? else {
        return Ok(Gate::Closed(StatusCode::NOT_FOUND.into_response()));
    };

    if !edit_access::may_edit(Page::Project(project_id), Editor::from(&*user)).await? {
        return Ok(Gate::Closed(StatusCode::NOT_FOUND.into_response()));
    }

    Ok(Gate::Open { user, project_id })
}

/// The project a slug names, if it names one.
async fn project_of(slug: &str) -> Result<Option<Ulid>, Error> {
    match Entity::load(slug.to_string()).await {
        Ok(entity) if matches!(entity.kind(), EntityKind::Project) => Ok(entity.target().as_ulid()),
        Ok(_) => Ok(None),
        Err(err) => match err.downcast_ref::<sqlx::Error>() {
            Some(sqlx::Error::RowNotFound) => Ok(None),
            _ => Err(err),
        },
    }
}

/// The Tools page: a content page (the `project-tools` entity), the same for
/// every project, saying what each of the others is for.
pub const TOOLS_PATH: &str = "/project-tools";

/// One of the pages the tabs link to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorPage {
    Project,
    Edit,
    Recruitment,
    Participants,
    Messages,
    Stats,
    Tools,
}

impl EditorPage {
    /// The tabs about the project itself, then those about the people who
    /// take part in it.
    const PROJECT: [EditorPage; 2] = [EditorPage::Project, EditorPage::Edit];
    const PEOPLE: [EditorPage; 5] = [
        EditorPage::Recruitment,
        EditorPage::Participants,
        EditorPage::Messages,
        EditorPage::Stats,
        EditorPage::Tools,
    ];

    fn label(self) -> &'static str {
        match self {
            EditorPage::Project => "View",
            EditorPage::Edit => "Edit",
            EditorPage::Recruitment => "Recruitment",
            EditorPage::Participants => "Volunteer Manager",
            EditorPage::Messages => "Messages",
            EditorPage::Stats => "Stats",
            EditorPage::Tools => "Tools",
        }
    }
}

/// The tabs, on the page `current` of the project `project_id`, whose slug
/// is `slug`.
#[derive(TemplateOnce)]
#[template(path = "component/project_editor_nav.stpl.html")]
pub struct EditorNav {
    groups: [Vec<Link>; 2],
}

struct Link {
    label: &'static str,
    href: String,
    current: bool,
}

impl EditorNav {
    /// The tabs; `data_form` is the project's open main form, whose data a
    /// tab after Edit downloads.
    pub fn new(
        slug: &str,
        project_id: impl std::fmt::Display,
        current: EditorPage,
        data_form: Option<Ulid>,
    ) -> EditorNav {
        let page = EntityKind::Project.path(slug);
        let link = |target: EditorPage| Link {
            label: target.label(),
            href: match target {
                EditorPage::Project => page.clone(),
                EditorPage::Edit => format!("{page}/edit"),
                EditorPage::Messages => entity_messages::inbox_path(&project_id),
                EditorPage::Participants => super::participants::path_from_page(&page),
                EditorPage::Stats => super::stats::path_from_page(&page),
                EditorPage::Recruitment => people_finder::PATH.to_string(),
                EditorPage::Tools => TOOLS_PATH.to_string(),
            },
            current: target == current,
        };

        let mut project: Vec<Link> = EditorPage::PROJECT.into_iter().map(link).collect();
        if let Some(form_id) = data_form {
            project.push(Link {
                label: "Download data",
                href: hosted_form::submissions_csv_path(form_id),
                current: false,
            });
        }

        EditorNav {
            groups: [project, EditorPage::PEOPLE.into_iter().map(link).collect()],
        }
    }
}

/// The open main form of the project `project_id`, whose data its editors
/// download, if it has one. The tab is left out when the forms can't be
/// listed, rather than the page failing for want of it.
pub async fn data_form(project_id: Ulid) -> Option<Ulid> {
    let forms = common::service::request::<Vec<common::message::form::FormSummary>>(
        "user.forms.for_project",
        project_id.to_string(),
    )
    .await
    .inspect_err(|e| tracing::warn!("Couldn't list the forms of the project {project_id}: {e:#}"))
    .ok()?;
    hosted_form::open_main(forms).map(|form| form.form_id)
}

/// The head of one of the project's own editor pages: the tabs, and its
/// title over the project's name, which links to the project's page.
#[derive(TemplateOnce)]
#[template(path = "component/project_editor_head.stpl.html")]
pub struct EditorHead {
    nav: EditorNav,
    title: &'static str,
    name: String,
    project_path: String,
}

impl EditorHead {
    /// The head of the page `page`, titled `title`, of the project
    /// `project_id`, whose slug is `slug` and whose name is `name`.
    pub async fn of(
        slug: &str,
        project_id: Ulid,
        page: EditorPage,
        title: &'static str,
        name: String,
    ) -> EditorHead {
        EditorHead {
            nav: EditorNav::new(slug, project_id, page, data_form(project_id).await),
            title,
            name,
            project_path: EntityKind::Project.path(slug),
        }
    }
}

/// One of the project's own editor pages: its head, then `content`.
#[derive(TemplateOnce)]
#[template(path = "component/project_editor_frame.stpl.html")]
pub struct EditorFrame<C: TemplateOnce> {
    pub head: EditorHead,
    pub content: C,
}

impl<C: TemplateOnce> EditorFrame<C> {
    /// `content`, the page `page`, titled `title`, of the project
    /// `project_id`, whose slug is `slug` and whose name is `name`.
    pub async fn of(
        slug: &str,
        project_id: Ulid,
        page: EditorPage,
        title: &'static str,
        name: String,
        content: C,
    ) -> EditorFrame<C> {
        EditorFrame {
            head: EditorHead::of(slug, project_id, page, title, name).await,
            content,
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn tabs(data_form: Option<Ulid>) -> String {
        EditorNav::new("fern-watch", Ulid::nil(), EditorPage::Stats, data_form)
            .render_once()
            .unwrap()
    }

    #[test]
    fn the_projects_tabs_come_before_its_peoples() {
        let html = tabs(None);
        check!(html.matches("<ul>").count() == 2);
        let (project, people) = html.split_once("</ul>").unwrap();
        check!(project.contains(r#"<a href="/projects/fern-watch">View</a>"#));
        check!(project.contains(r#"<a href="/projects/fern-watch/edit">Edit</a>"#));
        check!(people.contains(">Recruitment</a>"));
        check!(people.contains(r#"aria-current="page">Stats</a>"#));
        check!(!html.contains("Download data"));
    }

    #[test]
    fn a_project_with_an_open_form_has_its_data_to_download_after_edit() {
        let form = Ulid::new();
        let html = tabs(Some(form));
        let (project, _) = html.split_once("</ul>").unwrap();
        let download = format!(r#"<a href="/-form/{form}/submissions.csv">Download data</a>"#);
        check!(project.contains(&download));
        check!(project.find(">Edit</a>").unwrap() < project.find(&download).unwrap());
    }
}
