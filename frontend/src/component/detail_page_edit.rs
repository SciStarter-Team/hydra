//! What an event's edit page changes besides its form, each on its own as
//! it's changed ([`EventEditPanels`]): its status, the larger event it's part
//! of, its contacts, its managers and its Facebook answers. A project has no
//! such parts: its form ([`crate::project::form`]) changes everything.

use anyhow::Error;
use common::{message::user::BasicInfo, service::log_activity, shared::db};
use poem::{
    IntoResponse, handler,
    web::{Html, Path, Query},
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use std::collections::HashMap;

use common::message::user::{UserByEmailRequest, UserByEmailResponse};
use common::service::request;

use crate::admin::autocomplete::resolve_user_names;
use crate::component::event_answers::{PartOfPicked, PartOfResults, PartOfSelected};
use crate::component::facebook_questions::FacebookAnswers;
use crate::component::floating_field::{FormError, FormErrors};
use crate::contact::{Contact, ContactRole};
use crate::event::facebook::FacebookEvent;
use crate::event::field::{EventField, EventFieldType, EventFieldValue};
use crate::event::part_of::LargerEvent;
use crate::event::rules;
use crate::middleware::authorization::Authenticated;
use crate::page_change::record_edit;
use crate::peering::LoadStorePeered;

use super::detail_page::DetailPageKind;

mod event_editors;
mod units;

pub use event_editors::EventEditPanels;
pub use units::EventPartOfDisplay;

// ---------------------------------------------------------------------------
// Permission
// ---------------------------------------------------------------------------

/// Whether `user` may edit the event `target_id`, by the rule every edit
/// follows ([`crate::edit_access`]), and is staff: `(can_edit, is_staff)`.
/// Nobody may edit what isn't an event here.
pub async fn check_edit_permission(
    target_id: &str,
    user: &BasicInfo,
) -> Result<(bool, bool), Error> {
    use crate::edit_access::{Editor, may_edit};

    let editor = Editor::from(user);

    let Ok(target) = Ulid::from_string(target_id) else {
        return Ok((false, editor.is_staff));
    };
    let is_event = sqlx::query_scalar!(
        r#"SELECT 1 as "v!: i32" FROM events WHERE event_id = ?"#,
        target_id
    )
    .fetch_optional(db())
    .await?
    .is_some();
    if !is_event {
        return Ok((false, editor.is_staff));
    }

    Ok((
        may_edit(DetailPageKind::Event.page(target), editor).await?,
        editor.is_staff,
    ))
}

/// Map any displayable error to a 500.
fn internal_error<E: std::fmt::Display>(e: E) -> poem::Error {
    poem::Error::from_string(e.to_string(), poem::http::StatusCode::INTERNAL_SERVER_ERROR)
}

fn auth_required() -> poem::Error {
    poem::Error::from_string(
        "Authentication required",
        poem::http::StatusCode::UNAUTHORIZED,
    )
}

/// The event `id`, which `user` may edit, and whether they're staff; or why
/// they can't (403).
async fn require_editor(id: &str, user: &BasicInfo) -> poem::Result<(Ulid, bool)> {
    let (can_edit, is_staff) = check_edit_permission(id, user)
        .await
        .map_err(internal_error)?;
    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }
    let target = Ulid::from_string(id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;
    Ok((target, is_staff))
}

/// Record that `user`, staff or not (`is_staff`), changed `what` of the
/// event `target`.
async fn log_edit(user: &BasicInfo, is_staff: bool, target: Ulid, what: &str) {
    let _ = log_activity(
        None,
        record_edit(DetailPageKind::Event, is_staff),
        user.user_id,
        target,
        what.to_string(),
    )
    .await;
}

// ---------------------------------------------------------------------------
// Additional fields: what the event form doesn't ask, edited one by one
// ---------------------------------------------------------------------------

/// A field of an event its edit page changes on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdditionalFieldType {
    Status,
}

impl AdditionalFieldType {
    pub const ALL: [AdditionalFieldType; 1] = [AdditionalFieldType::Status];

    /// The name it's addressed by (`/-detail/:id/field/:name`) and its
    /// changes recorded under.
    pub fn name(self) -> &'static str {
        match self {
            AdditionalFieldType::Status => "status",
        }
    }

    /// The field `name` addresses.
    pub fn named(name: &str) -> Option<AdditionalFieldType> {
        AdditionalFieldType::ALL
            .into_iter()
            .find(|field| field.name() == name)
    }

    pub fn label(self) -> &'static str {
        match self {
            AdditionalFieldType::Status => "Status",
        }
    }

    /// The values its editor offers, as (stored value, label).
    pub fn options(self) -> &'static [(&'static str, &'static str)] {
        match self {
            AdditionalFieldType::Status => &[("Active", "Active"), ("Cancelled", "Cancelled")],
        }
    }

    /// Its value for the event `id`, as stored.
    async fn read(self, id: &str) -> Result<String, Error> {
        match self {
            AdditionalFieldType::Status => Ok(sqlx::query_scalar!(
                r#"SELECT status as "v: String" FROM events WHERE event_id = ?"#,
                id
            )
            .fetch_one(db())
            .await?),
        }
    }

    /// Save `value` as its value for the event `event_id`.
    async fn save(self, event_id: Ulid, value: &str) -> Result<(), Error> {
        let field_value = match self {
            AdditionalFieldType::Status => EventFieldValue::Status(match value {
                "Active" => crate::event::EventStatus::Active,
                "Cancelled" => crate::event::EventStatus::Cancelled,
                "Expired" => crate::event::EventStatus::Expired,
                _ => return Err(anyhow::anyhow!("Invalid event status: {}", value)),
            }),
        };
        EventField::new(event_id, field_value).store().await
    }

    /// The field addressed by the path's `name`, or a 400.
    fn of_path(name: &str) -> poem::Result<AdditionalFieldType> {
        AdditionalFieldType::named(name).ok_or_else(|| {
            poem::Error::from_string("Unknown field", poem::http::StatusCode::BAD_REQUEST)
        })
    }
}

/// One additional field of the event `target_id`, as it stands, with the
/// button that opens its editor: in the panel, and in answer to a save or a
/// cancel.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_additional_field.stpl.html")]
pub struct AdditionalField {
    pub target_id: String,
    pub field: AdditionalFieldType,
    pub current_value: String,
}

impl AdditionalField {
    async fn load(target_id: &str, field: AdditionalFieldType) -> Result<Self, Error> {
        Ok(AdditionalField {
            target_id: target_id.to_string(),
            field,
            current_value: field.read(target_id).await?,
        })
    }
}

/// The panel of an event's additional fields.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_additional_fields.stpl.html")]
pub struct AdditionalFieldsDisplay {
    pub fields: Vec<AdditionalField>,
}

impl AdditionalFieldsDisplay {
    /// The panel of the event `target_id`'s additional fields, as they stand.
    pub async fn load(target_id: &str) -> Result<Self, Error> {
        let mut fields = Vec::new();
        for field in AdditionalFieldType::ALL {
            fields.push(AdditionalField::load(target_id, field).await?);
        }
        Ok(AdditionalFieldsDisplay { fields })
    }
}

/// The editor of one additional field.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_field_edit.stpl.html")]
struct FieldEditForm {
    target_id: String,
    field: AdditionalFieldType,
    current_value: String,
}

#[derive(serde::Deserialize)]
struct FieldForm {
    #[serde(default)]
    value: String,
}

/// GET /-detail/:id/field/:field_type — the field's editor
#[handler]
pub async fn get_edit_form(
    Path((id, field_type)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    require_editor(&id, &user).await?;
    let field = AdditionalFieldType::of_path(&field_type)?;

    let current_value = field.read(&id).await.map_err(internal_error)?;
    let html = FieldEditForm {
        target_id: id,
        field,
        current_value,
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// PUT /-detail/:id/field/:field_type — save the field, and show it saved
#[handler]
pub async fn save_field(
    Path((id, field_type)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<FieldForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;
    let field = AdditionalFieldType::of_path(&field_type)?;

    field
        .save(target, &form.value)
        .await
        .map_err(internal_error)?;
    log_edit(&user, is_staff, target, field.name()).await;

    let html = AdditionalField::load(&id, field)
        .await
        .map_err(internal_error)?
        .render_once()
        .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// GET /-detail/:id/field/:field_type/display — the field as it stands,
/// closing its editor
#[handler]
pub async fn get_display(
    Path((id, field_type)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    require_editor(&id, &user).await?;
    let field = AdditionalFieldType::of_path(&field_type)?;

    let html = AdditionalField::load(&id, field)
        .await
        .map_err(internal_error)?
        .render_once()
        .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

// ---------------------------------------------------------------------------
// The larger event an event is part of
// ---------------------------------------------------------------------------

/// GET /-detail/:id/part_of — the larger event the event is part of
#[handler]
pub async fn get_part_of_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::show::<EventPartOfDisplay>(&id, user_info.as_deref()).await
}

/// GET /-detail/:id/part_of/edit — the larger event, open to change
#[handler]
pub async fn edit_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::edit::<EventPartOfDisplay>(&id, user_info.as_deref()).await
}

/// PUT /-detail/:id/part_of — change the larger event the event is part of
#[handler]
pub async fn save_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    crate::form::QsForm(form): crate::form::QsForm<units::PartOfForm>,
) -> poem::Result<poem::Response> {
    units::save::<EventPartOfDisplay>(&id, user_info.as_deref(), form).await
}

/// What the part-of editor's search is given: the words typed.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct PartOfSearch {
    q: String,
}

/// GET /-detail/:id/part_of/search?q= — the published events, other than
/// this one, whose names hold the words typed, to pick the larger event from
#[handler]
pub async fn search_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    Query(query): Query<PartOfSearch>,
) -> poem::Result<poem::Response> {
    units::unit_editor::<EventPartOfDisplay>(&id, user_info.as_deref()).await?;
    let q = query.q.trim();
    if q.is_empty() {
        return Ok(Html(String::new()).into_response());
    }
    let events = LargerEvent::search(q, id.parse().ok())
        .await
        .map_err(internal_error)?;
    let html = PartOfResults {
        event_id: id,
        events,
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// What the part-of editor's pick is given: the event picked.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct PartOfPick {
    id: String,
}

/// GET /-detail/:id/part_of/pick?id= — pick the larger event, while it is
/// published: the pick, with the hidden field holding it and the cleared
/// results out of band
#[handler]
pub async fn pick_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    Query(pick): Query<PartOfPick>,
) -> poem::Result<poem::Response> {
    units::unit_editor::<EventPartOfDisplay>(&id, user_info.as_deref()).await?;
    let selected = PartOfSelected::picked(&id, &pick.id)
        .await
        .map_err(internal_error)?;
    let html = PartOfPicked { selected }
        .render_once()
        .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// GET /-detail/:id/part_of/clear — take back the larger event picked
#[handler]
pub async fn clear_part_of(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    units::unit_editor::<EventPartOfDisplay>(&id, user_info.as_deref()).await?;
    let html = PartOfPicked {
        selected: PartOfSelected::none(&id),
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

// ---------------------------------------------------------------------------
// Organizer contacts: private (editors-only) inline editor. Contact info is
// never sent to the public — the card is rendered only when can_edit, and
// changes peer through EventField::Contacts.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_contacts.stpl.html")]
pub struct ContactsDisplay {
    pub target_id: String,
    pub contacts: Vec<super::detail_page::ContactDisplay>,
    pub can_edit: bool,
}

#[derive(serde::Deserialize)]
struct ContactForm {
    #[serde(default)]
    role: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    affiliation: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    phone: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    url: String,
}

impl ContactForm {
    /// The email and contact form link, trimmed, when the contact can be
    /// saved; otherwise why not, for the editor. The contact is held to
    /// orrery's event form's rules: it is named, and an email or link it was
    /// `stored` with and that's left as it was still reaches it, though it
    /// wouldn't pass the checks made since.
    fn reach(&self, stored: Option<&Contact>) -> poem::Result<(&str, &str)> {
        let email = self.email.trim();
        let url = self.url.trim();
        rules::contact(
            &self.name,
            email,
            url,
            stored.map(|contact| (contact.email.as_str(), contact.url.as_deref().unwrap_or(""))),
        )
        .map_err(|refusal| {
            poem::Error::from_string(
                refusal.message.into_owned(),
                poem::http::StatusCode::BAD_REQUEST,
            )
        })?;
        Ok((email, url))
    }
}

fn parse_contact_role(role: &str) -> ContactRole {
    match role {
        "Manager" => ContactRole::Manager,
        "ContactPerson" => ContactRole::ContactPerson,
        "Technical" => ContactRole::Technical,
        "Notification" => ContactRole::Notification,
        _ => ContactRole::ContactPerson,
    }
}

fn contact_role_str(role: ContactRole) -> &'static str {
    match role {
        ContactRole::Manager => "Manager",
        ContactRole::ContactPerson => "ContactPerson",
        ContactRole::Technical => "Technical",
        ContactRole::Notification => "Notification",
    }
}

fn trimmed_option(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

pub fn contacts_to_display(contacts: &[Contact]) -> Vec<super::detail_page::ContactDisplay> {
    contacts
        .iter()
        .map(|c| super::detail_page::ContactDisplay {
            contact_id: c.contact_id.to_string(),
            name: c.name.clone().unwrap_or_default(),
            affiliation: c.affiliation.clone().unwrap_or_default(),
            email: c.email.clone(),
            phone: c.phone.clone().unwrap_or_default(),
            url: c.url.clone().unwrap_or_default(),
        })
        .collect()
}

/// The event's contacts, via the peered field.
async fn load_contacts(target: Ulid) -> Result<Vec<Contact>, Error> {
    match EventField::load((target, EventFieldType::Contacts))
        .await?
        .field
    {
        EventFieldValue::Contacts(contacts) => Ok(contacts.into_vec()),
        _ => Ok(Vec::new()),
    }
}

/// Save the event's contacts, via the peered field.
async fn store_contacts(target: Ulid, contacts: &[Contact]) -> Result<(), Error> {
    EventField::new(
        target,
        EventFieldValue::Contacts(contacts.to_vec().into_boxed_slice()),
    )
    .store()
    .await
}

fn contacts_response(target_id: String, contacts: &[Contact]) -> poem::Result<poem::Response> {
    let html = ContactsDisplay {
        target_id,
        contacts: contacts_to_display(contacts),
        can_edit: true,
    }
    .render_once()
    .map_err(internal_error)?;

    Ok(Html(html).into_response())
}

/// POST /-detail/:id/contacts — add an organizer contact (editors only).
#[handler]
pub async fn add_contact(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ContactForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let (email, url) = form.reach(None)?;

    let mut contacts = load_contacts(target).await.map_err(internal_error)?;
    contacts.push(Contact {
        contact_id: Ulid::new(),
        role: parse_contact_role(&form.role),
        name: trimmed_option(&form.name),
        affiliation: trimmed_option(&form.affiliation),
        email: email.to_string(),
        phone: trimmed_option(&form.phone),
        address: trimmed_option(&form.address),
        url: trimmed_option(url),
    });

    store_contacts(target, &contacts)
        .await
        .map_err(internal_error)?;

    log_edit(&user, is_staff, target, "contacts").await;

    contacts_response(id, &contacts)
}

/// DELETE /-detail/:id/contacts/:contact_id — remove an organizer contact.
#[handler]
pub async fn delete_contact(
    Path((id, contact_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let contacts: Vec<Contact> = load_contacts(target)
        .await
        .map_err(internal_error)?
        .into_iter()
        .filter(|c| c.contact_id.to_string() != contact_id)
        .collect();

    store_contacts(target, &contacts)
        .await
        .map_err(internal_error)?;

    log_edit(&user, is_staff, target, "contacts").await;

    contacts_response(id, &contacts)
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_contact_edit.stpl.html")]
pub struct ContactEditForm {
    pub target_id: String,
    pub contact_id: String,
    pub role: String,
    pub name: String,
    pub affiliation: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub url: String,
}

/// GET /-detail/:id/contacts — full contacts card (used to refresh / cancel an edit).
#[handler]
pub async fn get_contacts_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, _) = require_editor(&id, &user).await?;
    let contacts = load_contacts(target).await.map_err(internal_error)?;
    contacts_response(id, &contacts)
}

/// GET /-detail/:id/contacts/:contact_id/edit — inline edit form for one contact.
#[handler]
pub async fn get_contact_edit_form(
    Path((id, contact_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, _) = require_editor(&id, &user).await?;

    let contact = load_contacts(target)
        .await
        .map_err(internal_error)?
        .into_iter()
        .find(|c| c.contact_id.to_string() == contact_id)
        .ok_or_else(|| {
            poem::Error::from_string("Contact not found", poem::http::StatusCode::NOT_FOUND)
        })?;

    let html = ContactEditForm {
        target_id: id,
        contact_id,
        role: contact_role_str(contact.role).to_string(),
        name: contact.name.unwrap_or_default(),
        affiliation: contact.affiliation.unwrap_or_default(),
        email: contact.email,
        phone: contact.phone.unwrap_or_default(),
        address: contact.address.unwrap_or_default(),
        url: contact.url.unwrap_or_default(),
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// PUT /-detail/:id/contacts/:contact_id — save edits to a contact.
#[handler]
pub async fn update_contact(
    Path((id, contact_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ContactForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let mut contacts = load_contacts(target).await.map_err(internal_error)?;

    let found = contacts
        .iter_mut()
        .find(|c| c.contact_id.to_string() == contact_id);
    let Some(contact) = found else {
        return Err(poem::Error::from_string(
            "Contact not found",
            poem::http::StatusCode::NOT_FOUND,
        ));
    };
    let (email, url) = form.reach(Some(contact))?;
    contact.role = parse_contact_role(&form.role);
    contact.name = trimmed_option(&form.name);
    contact.affiliation = trimmed_option(&form.affiliation);
    contact.email = email.to_string();
    contact.phone = trimmed_option(&form.phone);
    contact.address = trimmed_option(&form.address);
    contact.url = trimmed_option(url);

    store_contacts(target, &contacts)
        .await
        .map_err(internal_error)?;

    log_edit(&user, is_staff, target, "contacts").await;

    contacts_response(id, &contacts)
}

// ---------------------------------------------------------------------------
// Facebook promotion: what the organizer said about promoting
// the event on Facebook, private to editors. The admin event page shows the
// same card, so staff read and change it in one place. Changes peer through
// EventField::FacebookEvent.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_facebook.stpl.html")]
pub struct FacebookEventDisplay {
    pub target_id: String,
    /// The answers as stored.
    pub facebook_event: FacebookEvent,
    /// A change that was refused, kept open in the form to be corrected.
    pub refused: Option<RefusedFacebookAnswers>,
}

pub struct RefusedFacebookAnswers {
    pub answers: FacebookEvent,
    pub errors: FormErrors,
}

impl FacebookEventDisplay {
    /// The answers the form starts from: a refused change, or the stored
    /// answers.
    fn form_answers(&self) -> &FacebookEvent {
        self.refused
            .as_ref()
            .map_or(&self.facebook_event, |refused| &refused.answers)
    }
}

/// An event's Facebook answers, via the peered field.
async fn load_facebook_event(event_id: Ulid) -> Result<FacebookEvent, Error> {
    match EventField::load((event_id, EventFieldType::FacebookEvent))
        .await?
        .field
    {
        EventFieldValue::FacebookEvent(facebook_event) => Ok(facebook_event),
        _ => Ok(FacebookEvent::default()),
    }
}

/// PUT /-detail/:id/facebook — record the organizer's Facebook answers
/// (editors only).
#[handler]
pub async fn update_facebook_event(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<FacebookAnswers>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let answers = form.facebook_event();

    let display = if let Some(problem) = answers.problem() {
        FacebookEventDisplay {
            target_id: id,
            facebook_event: load_facebook_event(target).await.map_err(internal_error)?,
            refused: Some(RefusedFacebookAnswers {
                answers,
                errors: FormError::at(problem.field, problem.message).into(),
            }),
        }
    } else {
        EventField::new(target, EventFieldValue::FacebookEvent(answers.clone()))
            .store()
            .await
            .map_err(internal_error)?;
        log_edit(&user, is_staff, target, "facebook_event").await;
        FacebookEventDisplay {
            target_id: id,
            facebook_event: answers,
            refused: None,
        }
    };

    let html = display.render_once().map_err(internal_error)?;
    Ok(Html(html).into_response())
}

// ---------------------------------------------------------------------------
// Page managers (non-staff editors): private (editors-only) inline editor,
// mirroring contacts. Changes peer through EventField::PageEditorIds.
// ---------------------------------------------------------------------------

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_managers.stpl.html")]
pub struct ManagersDisplay {
    pub target_id: String,
    pub managers: Vec<super::detail_page::ManagerDisplay>,
    pub can_edit: bool,
    pub error: Option<String>,
}

impl ManagersDisplay {
    /// The managers card of page `target_id`, whose managers are the
    /// accounts `ids`, open to change; `error` tells why the last change was
    /// refused. Each is shown by its email address, or its id when that
    /// can't be found.
    pub async fn of(target_id: String, ids: &[Ulid], error: Option<String>) -> Self {
        let resolved: HashMap<Ulid, String> = resolve_user_names(ids.to_vec())
            .await
            .unwrap_or_default()
            .into_iter()
            .collect();

        let managers = ids
            .iter()
            .map(|uid| super::detail_page::ManagerDisplay {
                user_id: uid.to_string(),
                email: resolved
                    .get(uid)
                    .cloned()
                    .unwrap_or_else(|| uid.to_string()),
            })
            .collect();

        ManagersDisplay {
            target_id,
            managers,
            can_edit: true,
            error,
        }
    }
}

#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_manager_edit.stpl.html")]
pub struct ManagerEditForm {
    pub target_id: String,
    pub user_id: String,
    pub email: String,
}

#[derive(serde::Deserialize)]
struct ManagerForm {
    #[serde(default)]
    email: String,
}

/// The event's managers (page editors), via the peered field.
async fn load_manager_ids(target: Ulid) -> Result<Vec<Ulid>, Error> {
    match EventField::load((target, EventFieldType::PageEditorIds))
        .await?
        .field
    {
        EventFieldValue::PageEditorIds(ids) => Ok(ids.into_vec()),
        _ => Ok(Vec::new()),
    }
}

/// Save the event's managers (page editors), via the peered field.
async fn store_manager_ids(target: Ulid, ids: &[Ulid]) -> Result<(), Error> {
    EventField::new(
        target,
        EventFieldValue::PageEditorIds(ids.to_vec().into_boxed_slice()),
    )
    .store()
    .await
}

async fn managers_response(
    target_id: String,
    ids: &[Ulid],
    error: Option<String>,
) -> poem::Result<poem::Response> {
    let html = ManagersDisplay::of(target_id, ids, error)
        .await
        .render_once()
        .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// Resolve an email address to a user id via the user service.
async fn user_id_for_email(email: &str) -> Option<Ulid> {
    let response: UserByEmailResponse = request(
        "user.search.by_email",
        UserByEmailRequest {
            email: email.to_string(),
        },
    )
    .await
    .ok()?;
    if !response.found {
        return None;
    }
    response.user_id.and_then(|s| s.parse::<Ulid>().ok())
}

/// GET /-detail/:id/managers — full managers card.
#[handler]
pub async fn get_managers_display(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, _) = require_editor(&id, &user).await?;
    let ids = load_manager_ids(target).await.map_err(internal_error)?;
    managers_response(id, &ids, None).await
}

/// POST /-detail/:id/managers — grant edit access to the account with this email.
#[handler]
pub async fn add_manager(
    Path(id): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ManagerForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let mut ids = load_manager_ids(target).await.map_err(internal_error)?;

    let email = form.email.trim();
    if email.is_empty() {
        return managers_response(id, &ids, Some("Enter an email address.".to_string())).await;
    }

    let Some(new_id) = user_id_for_email(email).await else {
        return managers_response(
            id,
            &ids,
            Some(format!("No SciStarter account found for {email}.")),
        )
        .await;
    };

    if !ids.contains(&new_id) {
        ids.push(new_id);
        store_manager_ids(target, &ids)
            .await
            .map_err(internal_error)?;
        log_edit(&user, is_staff, target, "managers").await;
    }

    managers_response(id, &ids, None).await
}

/// GET /-detail/:id/managers/:user_id/edit — inline edit form (change the account).
#[handler]
pub async fn get_manager_edit_form(
    Path((id, user_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    require_editor(&id, &user).await?;

    let email = if let Ok(uid) = user_id.parse::<Ulid>() {
        resolve_user_names(vec![uid])
            .await
            .unwrap_or_default()
            .into_iter()
            .next()
            .map(|(_, email)| email)
            .unwrap_or_else(|| user_id.clone())
    } else {
        user_id.clone()
    };

    let html = ManagerEditForm {
        target_id: id,
        user_id,
        email,
    }
    .render_once()
    .map_err(internal_error)?;
    Ok(Html(html).into_response())
}

/// PUT /-detail/:id/managers/:user_id — replace this manager with the account for a new email.
#[handler]
pub async fn update_manager(
    Path((id, user_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(form): poem::web::Form<ManagerForm>,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let mut ids = load_manager_ids(target).await.map_err(internal_error)?;

    let email = form.email.trim();
    let Some(new_id) = user_id_for_email(email).await else {
        return managers_response(
            id,
            &ids,
            Some(format!("No SciStarter account found for {email}.")),
        )
        .await;
    };

    // Drop the edited entry (and any existing copy of the new account), then
    // add the new account once — leaving exactly one entry for it.
    ids.retain(|uid| uid.to_string() != user_id && *uid != new_id);
    ids.push(new_id);

    store_manager_ids(target, &ids)
        .await
        .map_err(internal_error)?;

    log_edit(&user, is_staff, target, "managers").await;

    managers_response(id, &ids, None).await
}

/// DELETE /-detail/:id/managers/:user_id — revoke edit access.
#[handler]
pub async fn delete_manager(
    Path((id, user_id)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let user = user_info.ok_or_else(auth_required)?;
    let (target, is_staff) = require_editor(&id, &user).await?;

    let ids: Vec<Ulid> = load_manager_ids(target)
        .await
        .map_err(internal_error)?
        .into_iter()
        .filter(|uid| uid.to_string() != user_id)
        .collect();

    store_manager_ids(target, &ids)
        .await
        .map_err(internal_error)?;

    log_edit(&user, is_staff, target, "managers").await;

    managers_response(id, &ids, None).await
}
