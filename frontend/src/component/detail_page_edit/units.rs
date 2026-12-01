//! A part of an event its edit page changes on its own, beside the event
//! form: the larger event it is part of ([`EventPartOfDisplay`]), which the
//! form doesn't ask. It is shown, opened for change and saved by [`show`],
//! [`edit`] and [`save`].

use anyhow::Error;
use common::{message::user::BasicInfo, service::log_activity};
use poem::{IntoResponse, Response, web::Html};
use sailfish::TemplateOnce;
use ulid::Ulid;

use crate::{
    component::{
        detail_page::DetailPageKind, event_answers::PartOfSelected, floating_field::FormErrors,
    },
    event::{
        field::{EventField, EventFieldValue},
        part_of::{self, LargerEvent},
    },
    page_change::record_edit,
    peering::LoadStorePeered,
};

use super::{check_edit_permission, internal_error};

/// A part of an event the event page changes as a whole: its display, which
/// opens, to an editor, onto the form that changes it.
pub trait EventUnit: TemplateOnce + Sized + Send {
    /// The part's path under `/-detail/:id/`, and the name its changes are
    /// recorded under.
    const NAME: &'static str;

    /// Whether only staff change the part, which the event's other editors
    /// see as it stands: one the event form no longer asks.
    const STAFF_ONLY: bool = false;

    /// The part as its form submits it.
    type Form: Send + Sync;

    /// The part as it is saved.
    type Value: PartialEq + Send + Sync;

    /// The display of the event `id`'s part as it now stands, to someone who
    /// can edit it or not, and is staff or not.
    fn load(
        id: &str,
        can_edit: bool,
        is_staff: bool,
    ) -> impl Future<Output = Result<Self, Error>> + Send;

    /// The part as it is saved, to change.
    fn stored(id: &str) -> impl Future<Output = Result<Self::Value, Error>> + Send;

    /// The form holding the part as it is saved.
    fn form_of(id: &str) -> impl Future<Output = Result<Self::Form, Error>> + Send;

    /// Open the display onto `form`, refused for `errors` when it was.
    fn open(
        &mut self,
        form: Self::Form,
        errors: FormErrors,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// The part `form` settles on, by the rules orrery's event form keeps,
    /// or everything that keeps it from being saved over `stored`.
    fn settle(
        id: &str,
        form: &Self::Form,
        stored: &Self::Value,
    ) -> impl Future<Output = Result<Result<Self::Value, FormErrors>, Error>> + Send;

    /// The change saving `value` is.
    fn change(value: Self::Value) -> EventFieldValue;

    /// Once a change is saved, show what else it changed, out of band.
    fn saved(
        &mut self,
        _id: &str,
        _is_staff: bool,
    ) -> impl Future<Output = Result<(), Error>> + Send {
        async { Ok(()) }
    }
}

/// Whether someone who can edit the event (`can_edit`), and is staff or
/// not, changes the part `U`.
pub fn may_edit<U: EventUnit>(can_edit: bool, is_staff: bool) -> bool {
    can_edit && (is_staff || !U::STAFF_ONLY)
}

/// Whether `user` may change the event `id`'s part `U`, and is staff; or why
/// they can't.
pub async fn unit_editor<U: EventUnit>(id: &str, user: Option<&BasicInfo>) -> poem::Result<bool> {
    let is_staff = event_editor(id, user).await?;
    if !may_edit::<U>(true, is_staff) {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }
    Ok(is_staff)
}

/// Whether `user` may edit the event `id`, and is staff; or why they can't.
async fn event_editor(id: &str, user: Option<&BasicInfo>) -> poem::Result<bool> {
    let user = user.ok_or_else(|| {
        poem::Error::from_string(
            "Authentication required",
            poem::http::StatusCode::UNAUTHORIZED,
        )
    })?;
    let (can_edit, is_staff) = check_edit_permission(id, user)
        .await
        .map_err(internal_error)?;
    if !can_edit {
        return Err(poem::Error::from_string(
            "Forbidden",
            poem::http::StatusCode::FORBIDDEN,
        ));
    }
    Ok(is_staff)
}

fn respond(unit: impl TemplateOnce) -> poem::Result<Response> {
    Ok(Html(unit.render_once().map_err(internal_error)?).into_response())
}

/// GET `/-detail/:id/<part>`: the part as it now stands.
pub async fn show<U: EventUnit>(id: &str, user: Option<&BasicInfo>) -> poem::Result<Response> {
    let (can_edit, is_staff) = match user {
        Some(user) => check_edit_permission(id, user)
            .await
            .unwrap_or((false, false)),
        None => (false, false),
    };
    respond(
        U::load(id, may_edit::<U>(can_edit, is_staff), is_staff)
            .await
            .map_err(internal_error)?,
    )
}

/// GET `/-detail/:id/<part>/edit`: the part, open to change.
pub async fn edit<U: EventUnit>(id: &str, user: Option<&BasicInfo>) -> poem::Result<Response> {
    let is_staff = unit_editor::<U>(id, user).await?;
    let mut unit = U::load(id, true, is_staff).await.map_err(internal_error)?;
    let form = U::form_of(id).await.map_err(internal_error)?;
    unit.open(form, FormErrors::new())
        .await
        .map_err(internal_error)?;
    respond(unit)
}

/// PUT `/-detail/:id/<part>`: change the part, or say why it can't be.
pub async fn save<U: EventUnit>(
    id: &str,
    user: Option<&BasicInfo>,
    form: U::Form,
) -> poem::Result<Response> {
    let is_staff = unit_editor::<U>(id, user).await?;
    let user = user.expect("an editor is signed in");
    let target = Ulid::from_string(id).map_err(|e| {
        poem::Error::from_string(e.to_string(), poem::http::StatusCode::BAD_REQUEST)
    })?;

    let stored = U::stored(id).await.map_err(internal_error)?;
    let value = match U::settle(id, &form, &stored)
        .await
        .map_err(internal_error)?
    {
        Ok(value) => value,
        Err(errors) => {
            let mut unit = U::load(id, true, is_staff).await.map_err(internal_error)?;
            unit.open(form, errors).await.map_err(internal_error)?;
            return respond(unit);
        }
    };

    if value != stored {
        EventField::new(target, U::change(value))
            .store()
            .await
            .map_err(internal_error)?;
        let _ = log_activity(
            None,
            record_edit(DetailPageKind::Event, is_staff),
            user.user_id,
            target,
            U::NAME.to_string(),
        )
        .await;
    }

    let mut unit = U::load(id, true, is_staff).await.map_err(internal_error)?;
    unit.saved(id, is_staff).await.map_err(internal_error)?;
    respond(unit)
}

// ---------------------------------------------------------------------------
// Part of a larger event
// ---------------------------------------------------------------------------

/// The event page's "Part of" row: the larger event this one is part of,
/// named and linked while it is published. The event form no longer asks it
/// (Darlene's review), so only staff change it; an edit by anyone else
/// keeps it as it was saved.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_page_part_of.stpl.html")]
pub struct EventPartOfDisplay {
    target_id: String,
    can_edit: bool,
    /// The larger event, as it is saved.
    part_of: Option<Ulid>,
    /// It, while it is published.
    larger: Option<LargerEvent>,
    /// The form, with the larger event it picks.
    editing: Option<PartOfSelected>,
    errors: FormErrors,
}

impl EventPartOfDisplay {
    /// The row from the event page's own values, to someone who can edit
    /// the event or not, and is staff or not: the larger event saved, and it
    /// while it is published.
    pub fn new(
        target_id: String,
        can_edit: bool,
        is_staff: bool,
        part_of: Option<Ulid>,
        larger: Option<LargerEvent>,
    ) -> Self {
        EventPartOfDisplay {
            target_id,
            can_edit: may_edit::<Self>(can_edit, is_staff),
            part_of,
            larger,
            editing: None,
            errors: FormErrors::new(),
        }
    }
}

/// The larger event as its editor submits it, named as the add event form
/// names it.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct PartOfForm {
    part_of: String,
}

impl EventUnit for EventPartOfDisplay {
    const NAME: &'static str = "part_of";
    const STAFF_ONLY: bool = true;
    type Form = PartOfForm;
    type Value = Option<Ulid>;

    async fn load(id: &str, can_edit: bool, is_staff: bool) -> Result<Self, Error> {
        let part_of = Self::stored(id).await?;
        let larger = match part_of {
            Some(part_of) => LargerEvent::published(part_of).await?,
            None => None,
        };
        Ok(EventPartOfDisplay::new(
            id.to_string(),
            can_edit,
            is_staff,
            part_of,
            larger,
        ))
    }

    async fn stored(id: &str) -> Result<Option<Ulid>, Error> {
        part_of::read(Ulid::from_string(id)?).await
    }

    async fn form_of(id: &str) -> Result<PartOfForm, Error> {
        Ok(PartOfForm {
            part_of: Self::stored(id)
                .await?
                .map(|id| id.to_string())
                .unwrap_or_default(),
        })
    }

    async fn open(&mut self, form: PartOfForm, errors: FormErrors) -> Result<(), Error> {
        self.editing =
            Some(PartOfSelected::of(&self.target_id, form.part_of.trim().parse().ok()).await?);
        self.errors = errors;
        Ok(())
    }

    async fn settle(
        id: &str,
        form: &PartOfForm,
        stored: &Option<Ulid>,
    ) -> Result<Result<Option<Ulid>, FormErrors>, Error> {
        Ok(
            part_of::settle(Ulid::from_string(id)?, &form.part_of, *stored)
                .await?
                .map_err(|refusal| refusal.into_form_error(0).into()),
        )
    }

    fn change(value: Option<Ulid>) -> EventFieldValue {
        EventFieldValue::PartOf(value)
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn part_of_row(
        part_of: Option<Ulid>,
        larger: Option<LargerEvent>,
        can_edit: bool,
        is_staff: bool,
    ) -> String {
        EventPartOfDisplay::new(Ulid::nil().to_string(), can_edit, is_staff, part_of, larger)
            .render_once()
            .unwrap()
    }

    #[test]
    fn the_larger_event_is_linked_while_it_is_published() {
        let id = Ulid::from_string("01JBBBBBBBBBBBBBBBBBBBBBBB").unwrap();
        let larger = LargerEvent {
            event_id: id,
            name: "City Nature Challenge".to_string(),
            path: "/events/city-nature-challenge".to_string(),
        };
        let row = part_of_row(Some(id), Some(larger.clone()), false, false);
        check!(row.contains(r#"href="/events/city-nature-challenge">City Nature Challenge</a>"#));

        // One that isn't published is named to no one, and only staff, who
        // change it, are told one was picked.
        let row = part_of_row(Some(id), None, false, false);
        check!(!row.contains("Part of"));
        let row = part_of_row(Some(id), None, true, true);
        check!(row.contains("an event that isn&rsquo;t published"));
        check!(row.contains(r#"<div id="event-part-of" class="relative edit-only">"#));

        // The event's other editors see it as it stands, and can't change it.
        let row = part_of_row(Some(id), Some(larger), true, false);
        check!(row.contains("City Nature Challenge"));
        check!(!row.contains("/part_of/edit"));
        check!(!part_of_row(Some(id), None, true, false).contains("Part of"));
        check!(may_edit::<EventPartOfDisplay>(true, true));
        check!(!may_edit::<EventPartOfDisplay>(true, false));
    }

    #[test]
    fn the_larger_event_opens_onto_a_search_of_the_others() {
        let mut row = EventPartOfDisplay::new(Ulid::nil().to_string(), true, true, None, None);
        row.editing = Some(PartOfSelected::none(&Ulid::nil().to_string()));
        let html = row.render_once().unwrap();
        check!(html.contains(r#"hx-put="/-detail/00000000000000000000000000/part_of""#));
        check!(html.contains("Is this part of a larger event?"));
        check!(html.contains(r#"hx-get="/-detail/00000000000000000000000000/part_of/search""#));
        check!(html.contains(r#"<input type="hidden" name="part_of" id="part_of" value="">"#));
    }
}
