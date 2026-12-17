//! Showing an editor's page.
//!
//! Visitors see its live revision. Its editors (content editors and staff)
//! see its draft instead when they ask (`?draft`) or when it is not
//! published, with a bar saying so, and may see it as some other visitor
//! would (`?as=signed-out`, `?as=signed-in`, `?as=badge:NAME`), so that the
//! parts shown only to some visitors can be checked.

use std::sync::Arc;

use anyhow::{Error, anyhow};
use common::message::user::{BasicInfo, UserBadge};
use poem::{
    FromRequest, IntoResponse, Response,
    http::{StatusCode, header},
    web::{Html, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;

use super::{
    condition::{self, Viewer},
    grant::ContentEditor,
    markup::{self, WIDGET_ELEMENT},
    metadata::{self, PageType},
    page::{EditorPage, Revision},
};
use crate::{
    component::{
        Component, Head, StandardLayout,
        detail_page::{Representation, json_ld, markdown, markdown_response},
    },
    entity::Entity,
    indexing::{Directive, canonical_url},
    peering::LoadStorePeered,
    widget::{self, WidgetParams, WidgetRequest},
};

const DOMAIN: &str = env!("DOMAIN");

/// How an editor asks to see a page.
#[derive(Debug, Default, Deserialize)]
pub struct PreviewQuery {
    /// Show the draft rather than what visitors see.
    pub draft: Option<String>,
    /// Show it as this visitor would see it ([`Viewer::previewed_as`]).
    #[serde(rename = "as")]
    pub as_viewer: Option<String>,
}

/// Whether `user` may see a page's drafts: a content editor, or staff.
pub async fn may_preview(user: Option<&BasicInfo>) -> Result<bool, Error> {
    Ok(match user {
        Some(user) => user.is_staff || ContentEditor::is_editor(user.user_id).await?,
        None => false,
    })
}

/// The page `entity` addresses, as `req` asks for it: as HTML, or as
/// Markdown ([`Representation`]).
pub async fn response(
    entity: &Entity,
    user: Option<Arc<BasicInfo>>,
    req: &poem::Request,
) -> poem::Result<Response> {
    let page_id = entity
        .target()
        .as_ulid()
        .ok_or_else(|| poem::Error::from_status(StatusCode::NOT_FOUND))?;
    let page = EditorPage::load(page_id)
        .await
        .map_err(|_| poem::Error::from_status(StatusCode::NOT_FOUND))?;
    let Query(preview) = Query::<PreviewQuery>::from_request_without_body(req)
        .await
        .unwrap_or_default();

    let previewing = may_preview(user.as_deref()).await?;
    let showing_draft =
        previewing && (preview.draft.is_some() || !entity.publish() || page.live.is_none());

    let revision = if showing_draft {
        &page.head
    } else {
        page.live
            .as_ref()
            .ok_or_else(|| poem::Error::from_status(StatusCode::NOT_FOUND))?
    };

    let previewed_as = preview
        .as_viewer
        .as_deref()
        .filter(|_| previewing)
        .and_then(Viewer::previewed_as);

    let path = entity.canonical_path();
    let page_url = canonical_url(&path);
    let canonical = page_url.to_string();
    let markdown_url = format!("{canonical}{}", markdown::SUFFIX);
    let indexable = revision.indexable && !showing_draft && previewed_as.is_none();
    let widget_request = WidgetRequest {
        path: path.clone(),
        query: req.uri().query().unwrap_or_default().to_string(),
        user: user.clone(),
    };

    let mut response = match Representation::of(req) {
        // The page as a visitor who is not signed in reads it, unless an
        // editor asks to read it as someone else.
        Representation::Markdown => {
            let viewer = previewed_as.clone().unwrap_or_default();
            let shown = condition::shown_to(&revision.html, &viewer).map_err(Error::from)?;
            let body = expand_widgets(
                &shown,
                &WidgetRequest {
                    user: None,
                    ..widget_request
                },
            )
            .await?;
            markdown_response(metadata::markdown(revision, &body, &canonical)?, &canonical)?
        }
        Representation::Html => {
            let viewer = match previewed_as.clone() {
                Some(viewer) => viewer,
                None => viewer_of(user.as_deref(), revision).await,
            };
            let body = expand_widgets(&revision.html, &widget_request).await?;

            let bar = previewing.then(|| PreviewBar {
                path: path.clone(),
                published: entity.publish(),
                showing_draft,
                unpublished_changes: page.has_unpublished_changes(),
                previewed_as: preview.as_viewer.clone().filter(|_| previewed_as.is_some()),
                badges: revision
                    .conditions
                    .iter()
                    .filter_map(|condition| condition.badge())
                    .map(condition::badge_name)
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            });

            let language = crate::i18n::content_lang().code();
            let image = revision.image.as_deref().map(absolute_image);
            let crumbs = metadata::breadcrumbs(entity.slug(), &revision.title).await?;
            let questions = if revision.page_type == PageType::FaqPage {
                metadata::questions(
                    &condition::shown_to(&revision.html, &Viewer::default())
                        .map_err(Error::from)?,
                )
            } else {
                Vec::new()
            };
            let structured_data = json_ld(&metadata::json_ld(&metadata::Described {
                revision,
                url: &canonical,
                language,
                image: image.as_deref(),
                published: page.first_published.as_ref(),
                crumbs: &crumbs,
                questions: &questions,
            }));

            let layout = StandardLayout::new(
                path.clone(),
                EditorPageContent {
                    bar,
                    viewer_classes: viewer.classes(),
                    body,
                },
            )
            .prepare(user)
            .await?;

            let html = EditorPageView {
                head: Head::default().prepare(None).await?,
                layout,
                title: revision.title.clone(),
                description: revision.description.clone(),
                image,
                image_alt: revision.image_alt.clone(),
                og_type: revision.page_type.og_type(),
                published: page.first_published.as_ref().map(ToString::to_string),
                modified: revision.saved().to_string(),
                author: revision.author.clone(),
                canonical: canonical.clone(),
                markdown: markdown_url.clone(),
                structured_data,
                css: page_stylesheet(revision),
            }
            .render_once()
            .map_err(|error| poem::Error::from(anyhow!(error)))?;

            let mut response = Html(html).into_response();
            let headers = response.headers_mut();
            headers.insert(
                header::LINK,
                format!("<{markdown_url}>; rel=\"alternate\"; type=\"text/markdown\"")
                    .parse()
                    .map_err(Error::from)?,
            );
            headers.insert(header::VARY, "Accept".parse().expect("a valid header"));
            response
        }
    };

    // Either form of the page, a draft or a preview of it included, says
    // whether it is to be indexed.
    Directive::of_page(indexable, page_url).declare(&mut response);

    Ok(response)
}

/// Who `user` is, as far as the conditions of `revision` care: whether
/// they are signed in, and which of the badges it names they hold.
async fn viewer_of(user: Option<&BasicInfo>, revision: &Revision) -> Viewer {
    let Some(user) = user else {
        return Viewer::default();
    };

    let named: Vec<_> = revision
        .conditions
        .iter()
        .filter_map(|condition| condition.badge())
        .collect();
    let badges = if named.is_empty() {
        Vec::new()
    } else {
        match common::service::request::<Vec<UserBadge>>("user.badges.all", user.user_id).await {
            Ok(held) => held
                .into_iter()
                .map(|held| held.badge)
                .filter(|badge| named.contains(badge))
                .collect(),
            Err(error) => {
                // Shown as to someone without them: what a page hides is
                // never a secret, only something they would not need.
                tracing::error!("Looking up the badges of {}: {error:#}", user.user_id);
                Vec::new()
            }
        }
    };

    Viewer {
        signed_in: true,
        badges,
    }
}

/// The page's own styles: its utilities, then what hides the parts of it
/// not meant for its visitor. Safe to place in a `<style>` element: a `</`
/// is escaped, so that nothing in it can end the element.
fn page_stylesheet(revision: &Revision) -> String {
    let mut css = revision.css.clone();
    css.push_str(&condition::stylesheet(&revision.conditions));
    css.replace("</", "<\\/")
}

/// The picture a shared link shows, as an absolute address.
fn absolute_image(image: &str) -> String {
    let shown = crate::thumbnail::shown(image);
    if shown.starts_with('/') {
        format!("https://{DOMAIN}{shown}")
    } else {
        shown
    }
}

/// `html` with each widget's element replaced by what the widget shows for
/// `request`. A widget that fails shows nothing, rather than the page
/// failing with it.
async fn expand_widgets(html: &str, request: &WidgetRequest) -> Result<String, Error> {
    let mut placed: Vec<(String, Vec<(String, String)>)> = Vec::new();
    lol_html::rewrite_str(
        html,
        lol_html::RewriteStrSettings::new().append_element_content_handler(lol_html::element!(
            WIDGET_ELEMENT,
            |element| {
                let name = element.get_attribute("name").unwrap_or_default();
                let params = element
                    .attributes()
                    .iter()
                    .filter(|attribute| markup::is_widget_param(&attribute.name()))
                    .map(|attribute| (attribute.name(), attribute.value()))
                    .collect();
                placed.push((name, params));
                Ok(())
            }
        )),
    )?;

    if placed.is_empty() {
        return Ok(html.to_string());
    }

    let mut shown = Vec::with_capacity(placed.len());
    for (name, params) in &placed {
        let output = match widget::lookup(name) {
            Some(widget) => widget
                .render(request, WidgetParams::new(params))
                .await
                .unwrap_or_else(|error| {
                    tracing::error!("The {name} widget on {} failed: {error:#}", request.path);
                    String::new()
                }),
            None => String::new(),
        };
        shown.push(output);
    }

    let mut next = shown.into_iter();
    Ok(lol_html::rewrite_str(
        html,
        lol_html::RewriteStrSettings::new().append_element_content_handler(lol_html::element!(
            WIDGET_ELEMENT,
            |element| {
                let output = next.next().unwrap_or_default();
                element.replace(&output, lol_html::html_content::ContentType::Html);
                Ok(())
            }
        )),
    )?)
}

#[derive(TemplateOnce)]
#[template(path = "pages/editor_page.stpl.html")]
struct EditorPageView {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<EditorPageContent> as Component>::Prepared,
    title: String,
    description: String,
    image: Option<String>,
    image_alt: Option<String>,
    og_type: &'static str,
    /// When the page was first published, and when what is shown was saved.
    published: Option<String>,
    modified: String,
    author: Option<String>,
    canonical: String,
    /// The page's address as Markdown.
    markdown: String,
    /// Its schema.org description, safe inside a `<script>`.
    structured_data: String,
    css: String,
}

#[derive(TemplateOnce)]
#[template(path = "pages/editor_page_content.stpl.html")]
struct EditorPageContent {
    bar: Option<PreviewBar>,
    viewer_classes: String,
    body: String,
}

/// What an editor is told about the page they are looking at, and the ways
/// they can look at it.
struct PreviewBar {
    path: String,
    published: bool,
    showing_draft: bool,
    unpublished_changes: bool,
    /// Whom they are seeing it as, if not themselves.
    previewed_as: Option<String>,
    /// The badges its conditions name.
    badges: Vec<&'static str>,
}

impl PreviewBar {
    /// The address of this view with the visitor changed to `viewer`.
    fn as_link(&self, viewer: Option<&str>) -> String {
        let mut query = Vec::new();
        if self.showing_draft && self.published {
            query.push("draft".to_string());
        }
        if let Some(viewer) = viewer {
            query.push(format!("as={}", urlencoding::encode(viewer)));
        }
        if query.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, query.join("&"))
        }
    }

    /// The address of the draft, or of the published page.
    fn version_link(&self, draft: bool) -> String {
        if draft {
            format!("{}?draft", self.path)
        } else {
            self.path.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[tokio::test]
    async fn a_page_without_widgets_is_shown_as_it_is() {
        let html = r#"<h1 class="when-signed-in">Hi</h1>"#;

        check!(
            expand_widgets(html, &WidgetRequest::default())
                .await
                .unwrap()
                == html
        );
    }

    #[tokio::test]
    async fn an_unknown_widget_shows_nothing() {
        let shown = expand_widgets(
            r#"<p>Before</p><ss-widget name="nothing"></ss-widget><p>After</p>"#,
            &WidgetRequest::default(),
        )
        .await
        .unwrap();

        check!(shown == "<p>Before</p><p>After</p>");
    }

    #[test]
    fn the_stylesheet_cannot_end_its_element() {
        let revision = Revision {
            revision_id: ulid::Ulid::new(),
            page_id: ulid::Ulid::new(),
            title: String::new(),
            description: String::new(),
            image: None,
            image_alt: None,
            page_type: PageType::WebPage,
            indexable: true,
            author: None,
            html: String::new(),
            text: String::new(),
            css: ".a{content:'</style>'}".to_string(),
            conditions: Default::default(),
            saved_by: Some(ulid::Ulid::new()),
            via: String::new(),
            note: None,
        };

        check!(!page_stylesheet(&revision).contains("</"));
    }

    #[test]
    fn images_are_given_absolute_addresses() {
        check!(absolute_image("/-uploaded/x.png") == format!("https://{DOMAIN}/-uploaded/x.png"));
        check!(
            absolute_image("https://media.scistarter.org/a.png")
                == "https://media.scistarter.org/a.png"
        );
    }
}
