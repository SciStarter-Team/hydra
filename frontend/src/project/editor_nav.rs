//! The tabs a project's editors move between, as orrery's editor frame has
//! them: its page and its edit form, then the pages about the people who
//! take part, each at its own address under the project's. They are shown,
//! and the pages are open, only to those who may edit the project
//! (`edit_access::may_edit`), through [`gate`].
//!
//! Each editor page is shown in a frame ([`EditorFrame`]): a head
//! ([`EditorHead`]) of the tabs and the page's title over the project's
//! name, then the page's own content, all in the look of the project's
//! page.
//!
//! An event has no tabs, but the one editor page it shares with projects,
//! its Messages (`crate::message_box`), is gated and framed the same way:
//! [`gate_kind`], and a head without tabs.

use anyhow::Error;
use common::message::user::BasicInfo;
use poem::{IntoResponse, Response, http::StatusCode, web::Redirect};
use sailfish::TemplateOnce;
use std::sync::Arc;
use ulid::Ulid;

use crate::{
    component::{Component, Head, StandardLayout},
    edit_access::{self, Editor, Page},
    entity::{Entity, EntityKind},
    hosted_form,
    indexing::Directive,
    peering::LoadStorePeered,
};

/// Whether a request may see one of a project's (or an event's)
/// editor-only pages.
pub enum Gate {
    /// It may: it comes from `user`, who may edit the project (or event)
    /// `target`.
    Open { user: Arc<BasicInfo>, target: Ulid },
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
    gate_kind(EntityKind::Project, slug, here, user_info).await
}

/// Whether the request for `here`, a page of the `kind` (a project or an
/// event) whose slug is `slug`, from `user_info`, may see it.
pub async fn gate_kind(
    kind: EntityKind,
    slug: &str,
    here: &str,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<Gate, Error> {
    let Some(user) = user_info else {
        let next = format!("/login?next={}", urlencoding::encode(here));
        return Ok(Gate::Closed(Redirect::see_other(next).into_response()));
    };

    let page = match target_of(kind, slug).await? {
        Some(target) => match kind {
            EntityKind::Project => Some(Page::Project(target)),
            EntityKind::Event => Some(Page::Event(target)),
            _ => None,
        },
        None => None,
    };
    let Some(page) = page else {
        return Ok(Gate::Closed(StatusCode::NOT_FOUND.into_response()));
    };

    if !edit_access::may_edit(page, Editor::from(&*user)).await? {
        return Ok(Gate::Closed(StatusCode::NOT_FOUND.into_response()));
    }

    let target = match page {
        Page::Project(target) | Page::Event(target) => target,
    };
    Ok(Gate::Open { user, target })
}

/// What the `kind` whose slug is `slug` is, if a slug names one.
async fn target_of(kind: EntityKind, slug: &str) -> Result<Option<Ulid>, Error> {
    match Entity::load(slug.to_string()).await {
        Ok(entity) if *entity.kind() == kind => Ok(entity.target().as_ulid()),
        Ok(_) => Ok(None),
        Err(err) => match err.downcast_ref::<sqlx::Error>() {
            Some(sqlx::Error::RowNotFound) => Ok(None),
            _ => Err(err),
        },
    }
}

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

    /// Where the page is for the project whose page is at `project_page`.
    pub fn path_from_page(self, project_page: &str) -> String {
        match self {
            EditorPage::Project => project_page.to_string(),
            EditorPage::Edit => format!("{project_page}/edit"),
            EditorPage::Recruitment => format!("{project_page}/recruitment"),
            EditorPage::Participants => format!("{project_page}/participants"),
            EditorPage::Messages => crate::message_box::inbox_from_page(project_page),
            EditorPage::Stats => format!("{project_page}/stats"),
            EditorPage::Tools => format!("{project_page}/tools"),
        }
    }

    /// Where the page is for the project whose slug is `slug`.
    pub fn path(self, slug: &str) -> String {
        self.path_from_page(&EntityKind::Project.path(slug))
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
    pub fn new(slug: &str, current: EditorPage, data_form: Option<Ulid>) -> EditorNav {
        let page = EntityKind::Project.path(slug);
        let link = |target: EditorPage| Link {
            label: target.label(),
            href: target.path_from_page(&page),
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
/// title over the project's name, which links to the project's page. An
/// event's has no tabs.
#[derive(TemplateOnce)]
#[template(path = "component/project_editor_head.stpl.html")]
pub struct EditorHead {
    nav: Option<EditorNav>,
    title: &'static str,
    name: String,
    page_path: String,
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
            nav: Some(EditorNav::new(slug, page, data_form(project_id).await)),
            title,
            name,
            page_path: EntityKind::Project.path(slug),
        }
    }

    /// The head of the page titled `title` of the event whose slug is `slug`
    /// and whose name is `name`.
    pub fn of_event(slug: &str, title: &'static str, name: String) -> EditorHead {
        EditorHead {
            nav: None,
            title,
            name,
            page_path: EntityKind::Event.path(slug),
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

/// A whole editor page: the frame in the site's layout, under `head`.
#[derive(TemplateOnce)]
#[template(path = "pages/project_editor.stpl.html")]
struct EditorDocument<C: TemplateOnce> {
    head: <Head as Component>::Prepared,
    title: String,
    layout: <StandardLayout<EditorFrame<C>> as Component>::Prepared,
}

impl<C: TemplateOnce> EditorFrame<C> {
    /// `content`, the page titled `title` of the event whose slug is `slug`
    /// and whose name is `name`.
    pub fn of_event(slug: &str, title: &'static str, name: String, content: C) -> EditorFrame<C> {
        EditorFrame {
            head: EditorHead::of_event(slug, title, name),
            content,
        }
    }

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

    /// The whole page, for `user`, at `here`, its document headed by
    /// `head`: titled with the page's title and the project's name, as
    /// orrery's are, and kept out of search engines.
    pub async fn respond(
        self,
        here: String,
        head: Head,
        user: Arc<BasicInfo>,
    ) -> Result<Response, Error> {
        let title = format!("{} | {}", self.head.title, self.head.name);
        let response = EditorDocument {
            head: head.prepare(None).await?,
            title,
            layout: StandardLayout::new(here, self).prepare(Some(user)).await?,
        }
        .into_response(None)
        .await?;
        // An editor's tools, not a page for search engines.
        Ok(Directive::NoIndex.declared_on(response))
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn tabs(data_form: Option<Ulid>) -> String {
        EditorNav::new("fern-watch", EditorPage::Stats, data_form)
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
        check!(people.contains(r#"<a href="/projects/fern-watch/recruitment">Recruitment</a>"#));
        check!(people.contains(r#"<a href="/projects/fern-watch/messages">Messages</a>"#));
        check!(people.contains(r#"<a href="/projects/fern-watch/tools">Tools</a>"#));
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
