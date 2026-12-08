//! The detail look's icons, one set for the event and project pages, the
//! finders and the add/edit forms, as orrery's `LineIcon`
//! (src/components/line_icon.rs) draws them: keep the two in step. Each is
//! drawn in lines of the text's colour, at the size the CSS gives it. Its
//! class on the `<svg>` lets a page's CSS size it, colour it or fill it.
//! Icons are hidden from assistive technology, because what each stands for
//! is always said in words beside it.

use sailfish::TemplateOnce;
use strum::{EnumIter, IntoStaticStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, IntoStaticStr)]
pub enum LineIcon {
    Calendar,
    /// A calendar with a plus: adding a date to the reader's calendar.
    CalendarAdd,
    Clock,
    Alarm,
    Repeat,
    Pin,
    Globe,
    Image,
    /// Who can take part.
    People,
    /// Admission.
    Ticket,
    /// A clipboard ticked: registration.
    Clipboard,
    /// A link that opens elsewhere.
    ExternalLink,
    Mail,
    Heart,
    Bookmark,
    Share,
    /// Closing a dialog or a panel.
    Close,
    /// The device's own position. A solid arrow, not a line drawing.
    Locate,
    /// A page of writing: what a project or event is about.
    Document,
    /// A path between two points: how to take part.
    Route,
    /// A magnifier: being found.
    Search,
    Link,
    /// What participants bring.
    Backpack,
    /// Promotion.
    Megaphone,
    /// Research.
    Flask,
    Sparkle,
    /// Being there in person (the Vue set's "person").
    Person,
    /// A screen: being there online.
    Screen,
    /// A screen and a person: there in person or online.
    Hybrid,
}

impl LineIcon {
    /// The icon's name, which orrery's set gives it too.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// The icon's drawing, on a 24 by 24 grid.
    fn paths(self) -> &'static str {
        match self {
            LineIcon::Calendar => {
                r#"<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/>"#
            }
            LineIcon::CalendarAdd => {
                r#"<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4M12 13v5M9.5 15.5h5"/>"#
            }
            LineIcon::Clock => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>"#,
            LineIcon::Alarm => {
                r#"<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2.5 2.5M5 3 2 6M19 3l3 3"/>"#
            }
            LineIcon::Repeat => {
                r#"<path d="M17 2l4 4-4 4"/><path d="M3 11V9a3 3 0 0 1 3-3h15"/><path d="M7 22l-4-4 4-4"/><path d="M21 13v2a3 3 0 0 1-3 3H3"/>"#
            }
            LineIcon::Pin => {
                r#"<path d="M12 21s-7-6.1-7-11a7 7 0 0 1 14 0c0 4.9-7 11-7 11z"/><circle cx="12" cy="10" r="2.5"/>"#
            }
            LineIcon::Globe => {
                r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.5 2.7 3.8 5.7 3.8 9s-1.3 6.3-3.8 9c-2.5-2.7-3.8-5.7-3.8-9S9.5 5.7 12 3z"/>"#
            }
            LineIcon::Image => {
                r#"<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="9" cy="10" r="2"/><path d="m21 16-5-5-9 9"/>"#
            }
            LineIcon::People => {
                r#"<circle cx="9" cy="8" r="3"/><path d="M3 20c0-3.3 2.7-6 6-6s6 2.7 6 6"/><circle cx="17" cy="9" r="2.5"/><path d="M15.5 14.2c2.9.3 5.5 2.6 5.5 5.8"/>"#
            }
            LineIcon::Ticket => {
                r#"<path d="M3 8a2 2 0 0 0 2-2h14a2 2 0 0 0 2 2v8a2 2 0 0 0-2 2H5a2 2 0 0 0-2-2z"/><path d="M14 7v2M14 11v2M14 15v2"/>"#
            }
            LineIcon::Clipboard => {
                r#"<path d="M9 4h6v3H9z"/><path d="M9 5H6v16h12V5h-3"/><path d="M9 13l2 2 4-4"/>"#
            }
            LineIcon::ExternalLink => r#"<path d="M7 17L17 7M9 7h8v8"/>"#,
            LineIcon::Mail => {
                r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 7l9 6 9-6"/>"#
            }
            LineIcon::Heart => {
                r#"<path d="M12 20s-7-4.4-7-10a4 4 0 0 1 7-2.6A4 4 0 0 1 19 10c0 5.6-7 10-7 10z"/>"#
            }
            LineIcon::Bookmark => r#"<path d="M6 3h12v18l-6-4-6 4z"/>"#,
            LineIcon::Share => {
                r#"<circle cx="18" cy="5" r="2.5"/><circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="19" r="2.5"/><path d="M8.2 10.8l7.6-4.4M8.2 13.2l7.6 4.4"/>"#
            }
            LineIcon::Close => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
            LineIcon::Locate => {
                r#"<path d="M21.7 2.3a1 1 0 0 0-1.06-.23l-18 7a1 1 0 0 0 .05 1.88l7.6 2.55 2.56 7.6a1 1 0 0 0 .92.68h.03a1 1 0 0 0 .93-.64l7-18a1 1 0 0 0-.03-.84z"/>"#
            }
            LineIcon::Document => {
                r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M9 13h6M9 17h6"/>"#
            }
            LineIcon::Route => {
                r#"<circle cx="6" cy="19" r="2.5"/><circle cx="18" cy="5" r="2.5"/><path d="M8.5 19h8a3.5 3.5 0 0 0 0-7h-9a3.5 3.5 0 0 1 0-7h8"/>"#
            }
            LineIcon::Search => r#"<circle cx="11" cy="11" r="7"/><path d="M16 16l5 5"/>"#,
            LineIcon::Link => {
                r#"<path d="M10 13a5 5 0 0 0 7.5.5l3-3a5 5 0 0 0-7-7l-1.7 1.7"/><path d="M14 11a5 5 0 0 0-7.5-.5l-3 3a5 5 0 0 0 7 7l1.7-1.7"/>"#
            }
            LineIcon::Backpack => {
                r#"<path d="M5 10a4 4 0 0 1 4-4h6a4 4 0 0 1 4 4v9a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2z"/><path d="M9 6V4.5A1.5 1.5 0 0 1 10.5 3h3A1.5 1.5 0 0 1 15 4.5V6M8 21v-5a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v5M9 11h6"/>"#
            }
            LineIcon::Megaphone => {
                r#"<path d="M3 11l18-5v12L3 14z"/><path d="M11.6 16.8a3 3 0 1 1-5.8-1.6"/>"#
            }
            LineIcon::Flask => {
                r#"<path d="M9 3h6M10 3v6.5L4.6 18.6A1.6 1.6 0 0 0 6 21h12a1.6 1.6 0 0 0 1.4-2.4L14 9.5V3"/><path d="M7 15h10"/>"#
            }
            LineIcon::Sparkle => {
                r#"<path d="M10 4l1.9 5.1L17 11l-5.1 1.9L10 18l-1.9-5.1L3 11l5.1-1.9z"/><path d="M18.5 3v4M16.5 5h4M18.5 16v4M16.5 18h4"/>"#
            }
            LineIcon::Person => r#"<circle cx="12" cy="8" r="4"/><path d="M4 21a8 8 0 0 1 16 0"/>"#,
            LineIcon::Screen => {
                r#"<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>"#
            }
            LineIcon::Hybrid => {
                r#"<rect x="2" y="3" width="13" height="10" rx="1.5"/><path d="M6 16h5M8.5 13v3"/><circle cx="18" cy="11" r="2.5"/><path d="M13.5 21a4.5 4.5 0 0 1 9 0"/>"#
            }
        }
    }

    /// Whether it's a solid shape rather than lines.
    pub fn solid(self) -> bool {
        matches!(self, LineIcon::Locate)
    }

    /// The icon, with `class` on its `<svg>`.
    pub fn with_class(self, class: &'static str) -> Icon {
        Icon { icon: self, class }
    }
}

/// An icon to draw.
#[derive(TemplateOnce)]
#[template(path = "site/line_icon.stpl.html")]
pub struct Icon {
    icon: LineIcon,
    class: &'static str,
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use sailfish::TemplateOnce;

    use super::LineIcon;

    #[test]
    fn an_icon_is_lines_in_the_text_colour_hidden_from_assistive_technology() {
        let html = LineIcon::Clock
            .with_class("detail__icon")
            .render_once()
            .unwrap();
        check!(html.starts_with(r#"<svg class="line-icon detail__icon" viewBox="0 0 24 24""#));
        check!(html.contains(r#"fill="none" stroke="currentColor""#));
        check!(html.contains(r#"aria-hidden="true" focusable="false""#));
        check!(html.contains(r#"<circle cx="12" cy="12" r="9"/>"#));
        check!(html.ends_with("</svg>"));
    }

    #[test]
    fn a_solid_icon_is_filled() {
        let html = LineIcon::Locate.with_class("").render_once().unwrap();
        check!(html.contains(r#"fill="currentColor" stroke="none""#));
    }
}
