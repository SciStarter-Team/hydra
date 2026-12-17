//! What a visitor who isn't signed in is told when they use something on an
//! event's or a project's page that's only for members, as orrery's
//! `detail::sign_in` tells them: a dialog that says what an account is for
//! there, and offers to make one or sign in to one. Whichever they choose,
//! they come back to the page, which finishes what they set out to do
//! (detail-page.js).

use sailfish::TemplateOnce;
use urlencoding::encode;

use crate::rewrite::Described;

/// Something on a page only members can do, which a visitor signed out is
/// asked to sign in for. The control a member uses for it carries its code
/// as `data-then` ([`then`]), and the one a visitor signed out uses, as
/// `data-sign-in` ([`opens`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembersOnly {
    Save,
    Lists,
    Message,
    Review,
}

impl MembersOnly {
    /// What a project's page asks a visitor signed out to sign in for.
    pub const ON_A_PROJECT: &'static [MembersOnly] = &[
        MembersOnly::Save,
        MembersOnly::Lists,
        MembersOnly::Message,
        MembersOnly::Review,
    ];

    /// What an event's page asks it for, when the event is published, as
    /// saving it needs.
    pub const ON_AN_EVENT: &'static [MembersOnly] = &[MembersOnly::Save];

    pub fn code(self) -> &'static str {
        match self {
            MembersOnly::Save => "save",
            MembersOnly::Lists => "lists",
            MembersOnly::Message => "message",
            MembersOnly::Review => "review",
        }
    }

    /// The dialog's heading.
    pub fn title(self, kind: Described) -> String {
        let noun = kind.noun();
        match self {
            MembersOnly::Save => format!("Save this {noun}"),
            MembersOnly::Lists => "Add it to your lists".into(),
            MembersOnly::Message => format!("Message this {noun}"),
            MembersOnly::Review => format!("Review this {noun}"),
        }
    }

    /// What an account is for here.
    pub fn why(self, kind: Described) -> String {
        let noun = kind.noun();
        match self {
            MembersOnly::Save => format!(
                "Create a free SciStarter account to save {noun}s and find them again on your dashboard."
            ),
            MembersOnly::Lists => "With a free SciStarter account, you can keep lists of projects: for yourself, a class or a group.".into(),
            MembersOnly::Message => {
                format!("Create a free SciStarter account to send the {noun}'s team a message.")
            }
            MembersOnly::Review => {
                "Create a free SciStarter account to tell others what taking part was like."
                    .into()
            }
        }
    }

    /// What happens once they're back.
    pub fn after(self) -> &'static str {
        match self {
            MembersOnly::Save => "We'll bring you back here and save it for you.",
            MembersOnly::Lists => "We'll bring you back here to choose a list.",
            MembersOnly::Message => "We'll bring you back here to write your message.",
            MembersOnly::Review => "We'll bring you back here to write your review.",
        }
    }
}

/// The dialog, for the page at `page`, saying what each of `offered` is
/// for: one part of it shown at a time, for the control that opened it.
#[derive(TemplateOnce)]
#[template(path = "pages/detail_sign_in.stpl.html")]
pub struct SignInDialog<'a> {
    pub page: &'a str,
    pub kind: Described,
    pub offered: &'static [MembersOnly],
}

/// Logging in, back to `page`.
pub fn log_in(page: &str) -> String {
    format!("/login?next={}", encode(page))
}

/// Making an account, back to `page`.
pub fn sign_up(page: &str) -> String {
    format!("/login?action=signup&next={}", encode(page))
}

/// The attributes that make a link to the login page open the dialog, for
/// `what`, where scripts run.
pub fn opens(what: MembersOnly) -> String {
    format!(
        r#" data-open-dialog="detail-sign-in" data-sign-in="{}" aria-haspopup="dialog""#,
        what.code()
    )
}

/// The attribute that marks a member's control for `what`, which the page
/// uses for them once they're back.
pub fn then(what: MembersOnly) -> String {
    format!(r#" data-then="{}""#, what.code())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_dialog_says_what_each_offer_is_for_and_comes_back_to_the_page() {
        let html = SignInDialog {
            page: "/projects/bee-count",
            kind: Described::Project,
            offered: &[MembersOnly::Save, MembersOnly::Message],
        }
        .render_once()
        .unwrap();
        check!(html.contains(r#"id="detail-sign-in""#));
        check!(html.contains(r#"<div data-sign-in-for="save">"#));
        check!(html.contains("Save this project"));
        check!(html.contains(r#"<div data-sign-in-for="message" hidden>"#));
        check!(!html.contains(r#"data-sign-in-for="lists""#));
        check!(html.contains(r#"href="/login?action=signup&amp;next=%2Fprojects%2Fbee-count""#));
        check!(html.contains(r#"href="/login?next=%2Fprojects%2Fbee-count""#));
    }

    #[test]
    fn an_event_is_saved_as_an_event() {
        check!(MembersOnly::Save.title(Described::Event) == "Save this event");
        check!(
            MembersOnly::Save
                .why(Described::Event)
                .contains("save events")
        );
    }
}
