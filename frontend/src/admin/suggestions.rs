//! Staff read the edits members suggest to pages, and mark each handled
//! with notes of their own, as on orrery's suggestion box
//! (`frontend.Suggestion` in its Django admin). user-service keeps them
//! (`user.suggestions.*`); a member sends one from a project page's
//! "Suggest an edit" dialog (`crate::component::detail_page::project`).
//! Nested under the already-`StaffOnly` `admin::routes()`.
//!
//! Until cutover, orrery's suggestions are listed too, copied by
//! user-service. Orrery keeps them meanwhile (`CopyKeeper`), so they're
//! shown here as they are there, and marked handled there.

use std::collections::HashMap;

use anyhow::Error;
use common::{
    message::{
        dashboard::{EntitySummary, EntitySummaryKind},
        suggestion::{
            Suggestion, SuggestionKind, SuggestionList, SuggestionOrigin, SuggestionUpdate,
            SuggestionUpdated,
        },
    },
    primary::CopyKeeper,
    service::{TriggerEvent, request, trigger_email},
};
use poem::{
    Endpoint, Route, get, handler, post,
    web::{Form, Html, Path, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use crate::{
    component::{AdminLayout, Component},
    dashboard::entity_summary,
    local_time::{TimeFormat, local_time},
    middleware::authorization::Authenticated,
};

/// The most suggestions the page lists.
const MOST_LISTED: u32 = 500;

pub fn routes() -> impl Endpoint {
    Route::new().at("/", get(index)).at("/:id", post(update))
}

/// Tells staff of suggestion `suggestion_id`, which `user_id` just made
/// about the page `about` (its slug) of kind `kind`, as orrery sends
/// `new-suggestion`, with the same merge fields, and links to the suggestion
/// on this page and to the page itself.
/// Who's told is the trigger's to say.
pub async fn tell_staff(suggestion_id: Ulid, kind: SuggestionKind, about: &str, user_id: Ulid) {
    let fields = [
        ("suggestion_id".to_string(), suggestion_id.to_string()),
        ("suggestion_kind".to_string(), kind.to_string()),
        ("suggestion_about".to_string(), about.to_string()),
        (
            "admin_link".to_string(),
            format!("https://{}{}", env!("DOMAIN"), anchor(suggestion_id)),
        ),
        (
            "suggestion_box_link".to_string(),
            format!("https://{}{}", env!("DOMAIN"), BOX),
        ),
    ];
    if let Err(e) = trigger_email(TriggerEvent::NewSuggestion, user_id, Some(&fields)).await {
        tracing::warn!("Couldn't tell staff of suggestion {suggestion_id}: {e:#}");
    }
}

/// This page: the suggestion box, where the open suggestions are listed.
const BOX: &str = "/-admin/suggestions";

/// Where suggestion `id` is on this page, handled or not.
fn anchor(id: Ulid) -> String {
    format!("{BOX}?all=1#suggestion-{id}")
}

#[derive(TemplateOnce)]
#[template(path = "admin/suggestions.stpl.html")]
struct SuggestionsPage {
    rows: Vec<SuggestionRow>,

    /// Whether the handled ones are listed too.
    all: bool,
}

/// One suggestion's `<tr>`, which saving staff's word on it swaps for
/// itself.
#[derive(TemplateOnce)]
#[template(path = "admin/suggestion_row.stpl.html")]
pub struct SuggestionRow {
    pub suggestion: Suggestion,

    /// The page it's about, if it's a page here.
    pub page: Option<EntitySummary>,

    /// Whether staff's word on it was just saved.
    pub saved: bool,
}

/// Where a suggestion's page is looked up: by its id, for one made here,
/// or by its slug, for a copy of one orrery took on a project's page.
#[derive(Debug, PartialEq, Eq, Hash)]
enum PageKey {
    Id(Ulid),
    Slug(String),
}

impl PageKey {
    fn of(origin: &SuggestionOrigin) -> Option<PageKey> {
        match origin {
            SuggestionOrigin::Hydra {
                kind: SuggestionKind::Project,
                about,
                ..
            } => Some(PageKey::Id(*about)),
            SuggestionOrigin::Orrery { kind, about, .. } if kind == "project" => {
                Some(PageKey::Slug(about.clone()))
            }
            SuggestionOrigin::Orrery { .. } => None,
        }
    }
}

impl SuggestionRow {
    fn when(&self) -> String {
        local_time(&self.suggestion.when, TimeFormat::DateTime)
    }

    /// The page's public path.
    fn page_href(&self) -> Option<String> {
        self.page.as_ref().map(entity_summary::entity_link)
    }

    /// Where the page is edited in the admin, if it's a page here.
    fn admin_href(&self) -> Option<String> {
        self.page
            .as_ref()
            .map(|page| format!("/-admin/projects/{}", page.id))
    }

    /// Where staff handle it in orrery's Django admin, if it's a copy of
    /// one of orrery's.
    fn orrery_admin_href(&self) -> Option<String> {
        self.suggestion.origin.orrery_id().map(|orrery_id| {
            format!(
                "https://scistarter.org/admin_teddybear/frontend/suggestion/{orrery_id}/change/"
            )
        })
    }

    /// Whether it's a copy orrery keeps, which staff mark handled there.
    fn kept_by_orrery(&self) -> bool {
        CopyKeeper::now().orrery_owns(self.suggestion.origin.orrery_id().map(i64::from))
    }
}

/// `suggestions`, each with the page it's about.
async fn rows(suggestions: Vec<Suggestion>) -> Result<Vec<SuggestionRow>, Error> {
    let keys: Vec<Option<PageKey>> = suggestions
        .iter()
        .map(|suggestion| PageKey::of(&suggestion.origin))
        .collect();
    let ids: Vec<String> = keys
        .iter()
        .filter_map(|key| match key {
            Some(PageKey::Id(id)) => Some(id.to_string()),
            _ => None,
        })
        .collect();
    let slugs: Vec<String> = keys
        .iter()
        .filter_map(|key| match key {
            Some(PageKey::Slug(slug)) => Some(slug.clone()),
            _ => None,
        })
        .collect();
    let (by_id, by_slug) = tokio::try_join!(
        entity_summary::lookup_batch(&ids),
        entity_summary::lookup_batch_by_slug(&slugs),
    )?;
    // Only projects: a suggestion is about a project's page.
    let pages: HashMap<PageKey, EntitySummary> = by_id
        .into_iter()
        .map(|page| (PageKey::Id(page.id), page))
        .chain(
            by_slug
                .into_iter()
                .map(|page| (PageKey::Slug(page.slug.clone()), page)),
        )
        .filter(|(_, page)| page.kind == EntitySummaryKind::Project)
        .collect();
    Ok(suggestions
        .into_iter()
        .zip(keys)
        .map(|(suggestion, key)| SuggestionRow {
            page: key.and_then(|key| pages.get(&key).cloned()),
            suggestion,
            saved: false,
        })
        .collect())
}

#[derive(Deserialize)]
struct IndexQuery {
    /// Any value lists the handled ones too.
    all: Option<String>,
}

#[handler]
async fn index(
    Authenticated(user_info): Authenticated,
    Query(query): Query<IndexQuery>,
) -> Result<poem::Response, Error> {
    let all = query.all.is_some();
    let suggestions: Vec<Suggestion> = request(
        "user.suggestions.list",
        SuggestionList {
            include_handled: all,
            limit: MOST_LISTED,
        },
    )
    .await?;
    let page = SuggestionsPage {
        rows: rows(suggestions).await?,
        all,
    };
    let prepared = AdminLayout::new("Suggestions", page)
        .with_sidebar_active("suggestions")
        .with_breadcrumb("Suggestions", Some("/-admin/suggestions"))
        .prepare(user_info)
        .await?;
    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(prepared.render_once()?))
}

#[derive(Deserialize)]
struct UpdateForm {
    /// Present when the "Handled" box is checked.
    handled: Option<String>,
    #[serde(default)]
    staff_notes: String,
}

#[handler]
async fn update(
    Path(id): Path<String>,
    Authenticated(_user_info): Authenticated,
    Form(form): Form<UpdateForm>,
) -> Result<Html<String>, Error> {
    let updated: SuggestionUpdated = request(
        "user.suggestions.update",
        SuggestionUpdate {
            suggestion_id: Ulid::from_string(&id)?,
            handled: form.handled.is_some(),
            staff_notes: form.staff_notes,
        },
    )
    .await?;
    let (suggestion, saved) = match updated {
        SuggestionUpdated::Updated(suggestion) => (suggestion, true),
        SuggestionUpdated::KeptByOrrery(suggestion) => (suggestion, false),
    };
    let mut row = rows(vec![suggestion]).await?.remove(0);
    row.saved = saved;
    Ok(Html(row.render_once()?))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use common::timestring::TimeString;

    use super::*;

    fn suggestion(origin: SuggestionOrigin) -> Suggestion {
        Suggestion {
            suggestion_id: "01JN83CEPG945JDYRZAJT1BQRS".parse().unwrap(),
            when: TimeString::try_from("2026-12-02T15:00:00Z".to_string()).unwrap(),
            origin,
            name: "Ada Lovelace".into(),
            email: "ada@example.org".into(),
            title: "People Finder Feedback".into(),
            text: "What happens to these emails?".into(),
            handled: true,
            staff_notes: "Answered by email.".into(),
        }
    }

    #[test]
    fn a_suggestion_is_looked_up_by_id_or_by_a_project_slug_from_orrery() {
        let about: Ulid = "01JN83CEPG945JDYRZAJT1BQRW".parse().unwrap();
        let orrery = |kind: &str| SuggestionOrigin::Orrery {
            orrery_id: 7,
            kind: kind.into(),
            about: "artifact-inspector".into(),
        };

        check!(
            PageKey::of(&SuggestionOrigin::Hydra {
                user_id: Ulid::nil(),
                kind: SuggestionKind::Project,
                about,
            }) == Some(PageKey::Id(about))
        );
        check!(PageKey::of(&orrery("project")) == Some(PageKey::Slug("artifact-inspector".into())));
        check!(PageKey::of(&orrery("tool")) == None);
        check!(PageKey::of(&orrery("web form")) == None);
    }

    #[test]
    fn a_copy_from_orrery_shows_orrerys_kind_and_about() {
        let html = SuggestionRow {
            suggestion: suggestion(SuggestionOrigin::Orrery {
                orrery_id: 7,
                kind: "web form".into(),
                about: "people-finder".into(),
            }),
            page: None,
            saved: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains("<div>From orrery</div>"));
        check!(html.contains(r#"<div class="text-gray-500">web form: people-finder</div>"#));
        check!(html.contains("People Finder Feedback"));
        check!(html.contains("What happens to these emails?"));
        check!(html.contains("ada@example.org"));
        check!(
            !html.contains("/-admin/users/"),
            "orrery keeps no account with it"
        );
        check!(!html.contains(">Edit</a>"));
        if CopyKeeper::now().orrery_keeps_copies() {
            check!(!html.contains("<form"));
            check!(html.contains("<div>Handled</div>"));
            check!(html.contains("Answered by email."));
            check!(html.contains(
                r#"href="https://scistarter.org/admin_teddybear/frontend/suggestion/7/change/""#
            ));
        } else {
            check!(html.contains(r#"hx-post="/-admin/suggestions/01JN83CEPG945JDYRZAJT1BQRS""#));
        }
    }

    #[test]
    fn a_suggestion_made_here_is_staffs_to_mark() {
        let html = SuggestionRow {
            suggestion: suggestion(SuggestionOrigin::Hydra {
                user_id: "01JN83CEPG945JDYRZAJT1BQRA".parse().unwrap(),
                kind: SuggestionKind::Project,
                about: "01JN83CEPG945JDYRZAJT1BQRW".parse().unwrap(),
            }),
            page: None,
            saved: true,
        }
        .render_once()
        .unwrap();

        check!(html.contains("A project no longer here"));
        check!(html.contains(r#"href="/-admin/users/01JN83CEPG945JDYRZAJT1BQRA">Account</a>"#));
        check!(html.contains(r#"hx-post="/-admin/suggestions/01JN83CEPG945JDYRZAJT1BQRS""#));
        check!(html.contains(r#"<span role="status" class="text-green-700">Saved</span>"#));
        check!(!html.contains("From orrery"));
    }
}
