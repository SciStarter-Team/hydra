//! The form that adds an event (`/add/event`) and edits one
//! (`/events/<slug>/edit`), as orrery's one event form does both: the same
//! fields, words and checks, judged against nothing for a new event and
//! against the event as saved for an edit ([`build::Original`]).
//!
//! A submission posts back to the form's own address, which answers htmx
//! with the form's shell alone and anything else with the whole page: the
//! shell with what stopped the submission; for an edit saved, the form as
//! saved, saying so; for a new event saved, a redirect to its page. Each
//! address has a `/check` beside it, which answers what's wrong with the
//! form as it stands, for the page's script to show as the person goes
//! (`js/detail-form.js`).
//!
//! What orrery's form doesn't ask -- the event's contacts, managers, its
//! Facebook answers and its status -- are edited on the edit page under the
//! form, each on its own ([`EventEditPanels`]), as staff edit them in the
//! admin, whose event page is this same form.

pub mod build;
pub mod values;

use std::sync::Arc;

use common::message::{
    log::Housekeeping,
    user::{BasicInfo, UserInfo},
};
use poem::{
    IntoResponse, Request, Response, handler,
    http::StatusCode,
    session::Session,
    web::{Html, Path, Query, Redirect},
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use self::{
    build::{Original, Saved, account_contact, build, pick_choices, settle_links},
    values::{EventForm, FormValues},
};
use crate::{
    add::{AddQuery, TagInput, published_on_arrival, same_name::SameNameHolder, session_exchange},
    audience::form::{AudienceAnswers, AudienceChoices},
    choice::{ChoiceCheckboxes, ChoiceList, ChoiceValue},
    component::{
        Component, Head, StandardLayout,
        detail_page::{DetailPageKind, PublishStatus},
        detail_page_edit::EventEditPanels,
        floating_field::{CheckAnswer, FormError, FormErrors},
        image_field::{ImageField, ImageLayout, ImageUrlInput},
        location_picker::LocationPicker,
    },
    edit_access::{Editor, Page},
    entity::{Entity, EntityKind},
    event::{admission::Admission, all::persist_new_event, choice_checkboxes},
    exchange::SubmissionExchange,
    form::QsForm,
    middleware::{authorization::Authenticated, same_origin::SameOrigin},
    page_change::record_edit,
    peering::LoadStorePeered,
    rewrite::{Described, RewriteOffer},
    submission::Submission,
};

/// Where the form adds an event.
pub const ADD_PATH: &str = "/add/event";

/// Where the add form asks what is wrong with it ([add_check]).
pub const ADD_CHECK_PATH: &str = "/add/event/check";

/// Where an edit form asks what is wrong with it ([edit_check]).
pub const EDIT_CHECK_PATH: &str = "/events/:slug/edit/check";

/// Where the form for the event at `slug` is.
pub fn edit_path(slug: &str) -> String {
    format!("{}/edit", super::detail::path(slug))
}

/// Where the form at `action` is checked as it stands.
fn check_path(action: &str) -> String {
    format!("{action}/check")
}

/// What an edit that couldn't be saved says, as orrery's form says it.
const EDIT_NOT_SAVED: &str = "Your changes couldn't be saved. Try again in a moment.";

/// What a new event that couldn't be saved says.
const ADD_NOT_SAVED: &str = "Your event couldn't be saved. Try again in a moment.";

/// The event a form edits, as its heading and links name it.
#[derive(Debug, Clone)]
pub struct Editing {
    pub event_id: Ulid,
    pub name: String,
    pub slug: String,
    /// Whether it's published, and whether it ever was: while it is, the
    /// form offers the switch taking it out of the listings.
    pub status: PublishStatus,
}

/// The form, with its heading and notices: what a submission swaps in place,
/// with htmx.
#[derive(TemplateOnce)]
#[template(path = "site/event_form.stpl.html")]
pub struct FormShell {
    /// The event edited, or `None` for a new one.
    editing: Option<Editing>,
    errors: FormErrors,
    values: FormValues,
    /// The exchange a new event is added through.
    exchange: Option<SubmissionExchange>,
    /// Whether that exchange publishes what this visitor adds as it arrives.
    publishes: bool,
    /// What the event picks from the lists that aren't asked with its
    /// location or who can participate, under "Help people discover your
    /// event": its topics, formats, and programs or campaigns.
    discover: Vec<ChoiceCheckboxes>,
    tags: TagInput,
    /// What's already listed under the event's name, under its field.
    same_name: SameNameHolder,
    /// The lists who the event is for is chosen from, and who it was saved
    /// for.
    audience: AudienceChoices,
    saved_audience: Option<AudienceAnswers>,
    location: LocationPicker,
    image: ImageField,
    /// Whether the last submission saved the edit, until the next change.
    just_saved: bool,
    /// Whether the form is a draft brought back, unsubmitted ([`add_draft`]).
    restored: bool,
    /// Whose draft a new event's form keeps, kept in the browser until it's
    /// submitted (js/detail-form.js): the account adding it. An edit keeps
    /// none.
    draft_owner: Option<Ulid>,
    /// The answer to "Admission" the event was saved with.
    kept_admission: Option<Admission>,
    /// The offer to rewrite the description.
    rewrite: RewriteOffer,
    /// Where the form posts.
    action: String,
}

impl FormShell {
    /// The form showing `values`, refused over `errors`, for `original`:
    /// offering what an edit keeps of what it was saved picking.
    pub async fn new(
        original: &Original,
        mut values: FormValues,
        errors: FormErrors,
        user: Option<&BasicInfo>,
    ) -> Result<Self, anyhow::Error> {
        let kept = |list| original.kept(list);
        let location = LocationPicker::build(
            &values.location_mode,
            &values.location_name,
            &values.address,
            &values.city,
            &values.state,
            &values.zip,
            &values.country,
            &values.latitude,
            &values.longitude,
            &values.location_description,
            "",
            &values.regions,
        )
        .with_place_query(&values.place_query)
        .for_events()
        .with_venues(
            ChoiceValue::offered(ChoiceList::EventVenue, kept(ChoiceList::EventVenue)).await?,
            &values.venue,
        )
        .errors(&errors);
        let image = ImageField {
            label: "Image link (instead of uploading)".to_string(),
            value: values.image.clone(),
            credit: Some(values.image_credit.clone()),
            layout: ImageLayout::Cover,
            heading: Some(crate::add::words::image_label(Described::Event)),
            required: true,
            problem: errors.described_by(ImageUrlInput::NAME),
            errors: Some(errors.clone()),
            link: true,
            saved: original.saved().map(|saved| saved.event.image.clone()),
        };
        // Whether the event is online, and the kind of venue it's held at,
        // are asked with its location, and who it's for in a section of its
        // own; the rest of what it picks is under "Help people discover your
        // event".
        let audience = AudienceChoices::load().await?;
        let saved_audience = original.saved_audience(&audience);
        let discover = vec![
            choice_checkboxes(
                "topics",
                ChoiceList::Topic,
                ChoiceValue::offered(ChoiceList::Topic, kept(ChoiceList::Topic)).await?,
                &values.topics,
            )
            .errors(&errors),
            choice_checkboxes(
                "formats",
                ChoiceList::EventFormat,
                ChoiceValue::offered(ChoiceList::EventFormat, kept(ChoiceList::EventFormat))
                    .await?,
                &values.formats,
            ),
            choice_checkboxes(
                "programs",
                ChoiceList::EventProgram,
                ChoiceValue::offered(ChoiceList::EventProgram, kept(ChoiceList::EventProgram))
                    .await?,
                &values.programs,
            ),
        ];
        let tags = TagInput {
            value: values.tags.clone(),
            help: crate::add::words::tags_help(Described::Event),
        };

        // An exchange is a new event's alone.
        let (exchange, publishes) = match original {
            Original::New => {
                let exchange = SubmissionExchange::find(&values.exchange).await?;
                if exchange.is_none() {
                    values.exchange.clear();
                }
                let publishes = published_on_arrival(exchange.as_ref(), user).await?;
                (exchange, publishes)
            }
            Original::Saved(_) => {
                values.exchange.clear();
                (None, false)
            }
        };

        let (editing, action) = match original.saved() {
            Some(saved) => (
                Some(Editing {
                    event_id: saved.event.event_id,
                    name: saved.event.name.clone(),
                    slug: saved.slug.clone(),
                    status: PublishStatus::of(saved.published, saved.event.published_at.is_some()),
                }),
                edit_path(&saved.slug),
            ),
            None => (None, ADD_PATH.to_string()),
        };
        let same_name = SameNameHolder::of(
            Described::Event,
            &values.name,
            editing.as_ref().map(|editing| editing.event_id),
        )
        .await?;

        Ok(FormShell {
            editing,
            errors,
            values,
            exchange,
            publishes,
            discover,
            tags,
            same_name,
            audience,
            saved_audience,
            location,
            image,
            just_saved: false,
            restored: false,
            draft_owner: match original {
                Original::New => user.map(|user| user.user_id),
                Original::Saved(_) => None,
            },
            kept_admission: original.kept_admission(),
            rewrite: RewriteOffer::new(Described::Event, "event-description"),
            action,
        })
    }

    /// The page's title.
    fn title(&self) -> String {
        match &self.editing {
            Some(editing) => format!("Edit {}", editing.name),
            None => "Add Your Event".to_string(),
        }
    }

    fn check_path(&self) -> String {
        check_path(&self.action)
    }
}

/// The page around the form: the form, and, for an edit, what the edit page
/// changes besides.
#[derive(TemplateOnce)]
#[template(path = "site/event_form_page.stpl.html")]
struct FormPage {
    title: String,
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<FormContent> as Component>::Prepared,
}

#[derive(TemplateOnce)]
#[template(path = "site/event_form_content.stpl.html")]
pub struct FormContent {
    shell: FormShell,
    panels: Option<EventEditPanels>,
}

impl FormContent {
    /// The form `shell` on its page: for an edit, with the edit page's
    /// panels under it, for someone who may edit the event.
    pub async fn around(shell: FormShell) -> Result<Self, anyhow::Error> {
        let panels = match &shell.editing {
            Some(editing) => Some(EventEditPanels::load(editing.event_id).await?),
            None => None,
        };
        Ok(FormContent { shell, panels })
    }

    /// The form for editing the event as `saved`, filled in as saved, with
    /// the edit page's panels under it: the edit page's, and the admin's.
    pub async fn edit(saved: Saved, is_staff: bool) -> Result<Self, anyhow::Error> {
        let values = FormValues::of_saved(&saved, is_staff).await?;
        let original = Original::Saved(Box::new(saved));
        let shell = FormShell::new(&original, values, FormErrors::new(), None).await?;
        Self::around(shell).await
    }
}

/// The form in reply to a request: the shell alone to htmx, else the whole
/// page, at `path`, with the edit page's panels for an edit.
async fn respond(
    req: &Request,
    shell: FormShell,
    path: String,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<Response, anyhow::Error> {
    if crate::htmx::from_htmx(req) {
        return Ok(Html(shell.render_once()?).into_response());
    }

    let title = shell.title();
    let content = FormContent::around(shell).await?;
    let layout = StandardLayout::new(path, content)
        .prepare(user_info)
        .await?;
    FormPage {
        title,
        head: Head::default().with_event_form().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

/// Send the visitor to `path`: with htmx, by telling it to; else by a
/// redirect.
fn go_to(req: &Request, path: &str) -> Response {
    if crate::htmx::from_htmx(req) {
        Response::builder().header("HX-Redirect", path).finish()
    } else {
        Redirect::see_other(path).into_response()
    }
}

/// GET `/add/event` -- the (empty) form for a new event. Adding one requires
/// signing in, so a visitor who isn't is invited to, in its place.
#[handler]
#[tracing::instrument]
pub async fn add_page(
    Authenticated(user_info): Authenticated,
    session: &Session,
    Query(query): Query<AddQuery>,
    req: &Request,
) -> Result<Response, anyhow::Error> {
    let exchange = session_exchange(session, &query).await?;

    if user_info.is_none() {
        return crate::add::SignIn::new("Add Your Event", "an event", ADD_PATH, &query)
            .page(ADD_PATH)
            .await;
    }

    let values = FormValues::blank(
        exchange
            .map(|exchange| exchange.path_id.to_string())
            .unwrap_or_default(),
    );
    let shell = FormShell::new(
        &Original::New,
        values,
        FormErrors::new(),
        user_info.as_deref(),
    )
    .await?;
    respond(req, shell, ADD_PATH.to_string(), user_info).await
}

/// POST `/add/event` -- check and save a new event, and go to its page,
/// which thanks the person for an event waiting for review; or the form
/// back, as submitted, with what stopped it.
#[handler]
#[tracing::instrument(skip(form))]
pub async fn add_submit(
    Authenticated(user_info): Authenticated,
    req: &Request,
    QsForm(form): QsForm<EventForm>,
) -> Result<Response, anyhow::Error> {
    let Some(user) = user_info.clone() else {
        // Signed out since the form was shown: the form sends them to sign in.
        return Ok(go_to(req, ADD_PATH));
    };
    let original = Original::New;

    let audience = AudienceChoices::load().await?;
    let event = match build(&form, &original, Editor::from(&*user).is_staff, &audience) {
        Ok(event) => event,
        Err(errors) => {
            let values = FormValues::submitted(&form, None);
            let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
            return respond(req, shell, ADD_PATH.to_string(), user_info).await;
        }
    };

    match add(event, &form, &original, &user).await {
        Ok(path) => Ok(go_to(req, &path)),
        Err(err) => {
            tracing::error!(?err, "Adding an event failed");
            let values = FormValues::submitted(&form, None);
            let errors = FormErrors::from(FormError::general(ADD_NOT_SAVED));
            let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
            respond(req, shell, ADD_PATH.to_string(), user_info).await
        }
    }
}

/// POST `/add/event/draft` -- a draft of a new event brought back, as the
/// form's script kept it in the tab (js/detail-form.js), so that what was
/// entered survives leaving the page and signing in again: the form filled
/// in with it, its problems not yet shown. Someone signed out is sent to the
/// form, which sends them to sign in.
#[handler]
#[tracing::instrument(skip(form))]
pub async fn add_draft(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    req: &Request,
    QsForm(form): QsForm<EventForm>,
) -> Result<Response, anyhow::Error> {
    let Some(user) = user_info.clone() else {
        return Ok(go_to(req, ADD_PATH));
    };
    let values = FormValues::submitted(&form, None);
    let mut shell = FormShell::new(&Original::New, values, FormErrors::new(), Some(&user)).await?;
    shell.restored = true;
    respond(req, shell, ADD_PATH.to_string(), user_info).await
}

/// Save the new `event`, checked and built from `form`, as `user` adds it:
/// theirs, with them as its contact, through the exchange the form names. Its
/// page's address is returned, asking it to thank them for an event waiting
/// for review.
async fn add(
    mut event: crate::event::all::EventAll,
    form: &EventForm,
    original: &Original,
    user: &BasicInfo,
) -> Result<String, anyhow::Error> {
    pick_choices(&mut event, form, original).await?;
    settle_links(&mut event, original).await?;
    event.page_creator_id = user.user_id;
    event.contacts = Box::new([account_contact(user.user_id).await?]);

    // Submitted through an exchange, it waits in that exchange's approval
    // queue (`reviewed` starts false), unless the exchange publishes it as
    // it arrives.
    let exchange = SubmissionExchange::find(&form.exchange).await?;
    let published = published_on_arrival(exchange.as_ref(), Some(user)).await?;
    event.exchange = exchange
        .as_ref()
        .map(|exchange| exchange.exchange_id.clone());
    event.reviewed = published;

    let entity = persist_new_event(
        event,
        user.user_id,
        exchange.as_ref(),
        published,
        &Submission::Submitted,
    )
    .await?;

    // Its page is the submitter's to see, published or not, as its creator;
    // one waiting for review thanks them for it.
    let path = entity.canonical_path();
    Ok(if published {
        path
    } else {
        format!(
            "{path}?{}",
            crate::component::detail_page::NEW_SUBMISSION_QUERY
        )
    })
}

/// The event whose page is at `slug`, as saved, for `user` to edit; not
/// found for anyone who may not, and for anyone signed out.
async fn editable(slug: &str, user: Option<&BasicInfo>) -> poem::Result<Saved> {
    let not_found = || poem::Error::from_status(StatusCode::NOT_FOUND);
    let user = user.ok_or_else(not_found)?;
    let entity = Entity::of_kind(slug, EntityKind::Event).await?;
    let event_id = entity.target().as_ulid().ok_or_else(not_found)?;
    if !crate::edit_access::may_edit(Page::Event(event_id), Editor::from(user)).await? {
        return Err(not_found());
    }
    Ok(Saved::load(event_id, entity.slug().to_string(), entity.publish()).await?)
}

/// GET `/events/:slug/edit` -- the form for the event, filled in as saved,
/// for those who may edit it.
#[handler]
#[tracing::instrument]
pub async fn edit_page(
    Authenticated(user_info): Authenticated,
    Path(slug): Path<String>,
    req: &Request,
) -> poem::Result<Response> {
    let saved = editable(&slug, user_info.as_deref()).await?;
    let is_staff = user_info.as_deref().is_some_and(|user| user.is_staff());
    let values = FormValues::of_saved(&saved, is_staff).await?;
    let original = Original::Saved(Box::new(saved));
    let shell = FormShell::new(&original, values, FormErrors::new(), user_info.as_deref()).await?;
    Ok(respond(req, shell, edit_path(&slug), user_info).await?)
}

/// POST `/events/:slug/edit` -- check and save an edit, and show the form
/// as saved, saying so; or the form as submitted, with what stopped it.
#[handler]
#[tracing::instrument(skip(form))]
pub async fn edit_submit(
    Authenticated(user_info): Authenticated,
    Path(slug): Path<String>,
    req: &Request,
    QsForm(form): QsForm<EventForm>,
) -> poem::Result<Response> {
    let saved = editable(&slug, user_info.as_deref()).await?;
    let user = user_info.clone().expect("an editor is signed in");
    let is_staff = user.is_staff();
    let path = edit_path(&saved.slug);
    let original = Original::Saved(Box::new(saved));

    let audience = AudienceChoices::load().await?;
    let mut event = match build(&form, &original, is_staff, &audience) {
        Ok(event) => event,
        Err(errors) => {
            let values = FormValues::submitted(&form, original.saved());
            let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
            return Ok(respond(req, shell, path, user_info).await?);
        }
    };

    let saved_edit = async {
        pick_choices(&mut event, &form, &original).await?;
        settle_links(&mut event, &original).await?;
        let saved = original.saved().expect("an edit is of a saved event");
        save(saved, event, form.publish.is_some(), &user).await
    }
    .await;

    let shell = match saved_edit {
        // As saved, which the save may have tidied (an address placed, say).
        Ok(()) => {
            let saved = editable(&slug, Some(&user)).await?;
            let values = FormValues::of_saved(&saved, is_staff).await?;
            let original = Original::Saved(Box::new(saved));
            let mut shell =
                FormShell::new(&original, values, FormErrors::new(), Some(&user)).await?;
            shell.just_saved = true;
            shell
        }
        Err(err) => {
            tracing::error!(%slug, ?err, "Saving an event's edit failed");
            let values = FormValues::submitted(&form, original.saved());
            let errors = FormErrors::from(FormError::general(EDIT_NOT_SAVED));
            FormShell::new(&original, values, errors, Some(&user)).await?
        }
    };
    Ok(respond(req, shell, path, user_info).await?)
}

/// Save `event`, an edit of `saved` that passed its checks, as `editor` made
/// it, taking the event out of the listings when it was published and the
/// edit turns the switch off (`publish`). Every edit of a whole event saves
/// here, the organizer's and staff's alike.
pub async fn save(
    saved: &Saved,
    mut event: crate::event::all::EventAll,
    publish: bool,
    editor: &BasicInfo,
) -> Result<(), anyhow::Error> {
    let event_id = event.event_id;
    let is_staff = editor.is_staff();

    if event.clone().canonical() != saved.event.clone().canonical() {
        // Placed before it's stored, so its peers are given the point.
        event.place().await;
        event.store().await?;
        if let Err(err) = common::service::log_activity(
            None,
            record_edit(DetailPageKind::Event, is_staff),
            editor.user_id,
            event_id,
            "form".to_string(),
        )
        .await
        {
            tracing::warn!(%event_id, ?err, "Could not record an event's edit");
        }
    }

    if saved.published && !publish {
        Entity::unpublish_page(EntityKind::Event, event_id).await?;
        if let Err(err) = common::service::log_activity(
            None,
            Housekeeping::EntityUnpublish,
            editor.user_id,
            event_id,
            None::<String>,
        )
        .await
        {
            tracing::warn!(%event_id, ?err, "Could not record an event's unpublishing");
        }
    }
    Ok(())
}

/// What's wrong with the form as it stands, for the page's script
/// ([`CheckAnswer`]), who it's for chosen from `audience`.
fn check_reply(
    form: &EventForm,
    original: &Original,
    audience: &AudienceChoices,
) -> Result<Response, anyhow::Error> {
    let errors = build(form, original, false, audience)
        .err()
        .unwrap_or_default();
    Ok(Html(CheckAnswer::new(&errors).render_once()?).into_response())
}

/// POST `/add/event/check` -- what's wrong with a new event's form as it
/// stands ([`check_reply`]).
#[handler]
#[tracing::instrument(skip(form))]
pub async fn add_check(QsForm(form): QsForm<EventForm>) -> Result<Response, anyhow::Error> {
    check_reply(&form, &Original::New, &AudienceChoices::load().await?)
}

/// POST `/events/:slug/edit/check` -- what's wrong with an edit's form as it
/// stands, judged against the event as saved ([`check_reply`]); not found
/// for anyone who may not edit it.
#[handler]
#[tracing::instrument(skip(form))]
pub async fn edit_check(
    Authenticated(user_info): Authenticated,
    Path(slug): Path<String>,
    QsForm(form): QsForm<EventForm>,
) -> poem::Result<Response> {
    let saved = editable(&slug, user_info.as_deref()).await?;
    let original = Original::Saved(Box::new(saved));
    Ok(check_reply(
        &form,
        &original,
        &AudienceChoices::load().await?,
    )?)
}

#[cfg(test)]
mod tests;
