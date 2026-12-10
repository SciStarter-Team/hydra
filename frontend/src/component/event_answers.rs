//! The answers orrery's event form asks about signing up for an event and
//! what attending it costs ("Registration required?" with the registration
//! link, and "Admission" with the price or the suggested
//! donation), as the add event form asks them and the event page's editors
//! ask them again. Each set of fields is one component, so both places ask in
//! the same words; `js/event-answers.js` shows each answer's own fields under
//! it.

use sailfish::TemplateOnce;

use crate::component::floating_field::FormErrors;
use crate::event::{admission::Admission, registration::Registration};

/// "Admission": free or paid, or, for an event saved with one, a suggested
/// donation; the price is asked under Paid and the donation under Suggested
/// donation. The two are the one `cost`; the one not asked is disabled, so
/// as not to submit.
#[derive(TemplateOnce)]
#[template(path = "site/admission_fields.stpl.html")]
pub struct AdmissionFields<'a> {
    pub admission: Option<Admission>,
    /// The answer the event was saved with, if any ([`Admission::offered`]).
    pub kept: Option<Admission>,
    pub cost: &'a str,
    /// Whether the answers carry their own legend, where nothing heads them.
    pub legend_shown: bool,
    pub errors: &'a FormErrors,
}

/// "Registration required?", and, when people must or may register, where
/// they register or get tickets. When registration opens isn't asked, as
/// orrery's form no longer asks it: what an event was saved with is kept.
#[derive(TemplateOnce)]
#[template(path = "site/registration_fields.stpl.html")]
pub struct RegistrationFields<'a> {
    pub registration: Option<Registration>,
    pub ticket_url: &'a str,
    pub errors: &'a FormErrors,
}
