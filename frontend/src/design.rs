//! What the design pages (static/design) read from the code rather than
//! keep a copy of: every icon the site draws, so that the icon guide shows,
//! and gives out for pasting, the icons the pages actually use.

use poem::{
    IntoResponse, handler,
    web::{Json, WithHeader},
};
use sailfish::TemplateOnce;
use serde::Serialize;
use strum::IntoEnumIterator;

use crate::component::{line_icon::LineIcon, social_mark::SocialMark};

/// One icon, drawn as a page draws it.
#[derive(Debug, Serialize)]
struct DrawnIcon {
    name: &'static str,
    /// Whether it's a solid shape rather than lines.
    solid: bool,
    svg: String,
}

/// Every icon, in the order its set lists them.
#[derive(Debug, Serialize)]
struct Icons {
    /// The detail look's icons ([`LineIcon`]).
    line: Vec<DrawnIcon>,
    /// The social networks' marks ([`SocialMark`]).
    social: Vec<DrawnIcon>,
}

fn icons_drawn() -> Icons {
    Icons {
        line: LineIcon::iter()
            .map(|icon| DrawnIcon {
                name: icon.name(),
                solid: icon.solid(),
                svg: icon.with_class("").render_once().expect("an icon renders"),
            })
            .collect(),
        social: SocialMark::iter()
            .map(|mark| DrawnIcon {
                name: mark.name(),
                solid: true,
                svg: mark.with_class("").render_once().expect("a mark renders"),
            })
            .collect(),
    }
}

/// GET `/-design/icons.json`: every icon, for the icon guide.
#[handler]
pub fn icons() -> WithHeader<Json<impl Serialize>> {
    Json(icons_drawn()).with_header("Cache-Control", "public, max-age=3600")
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::icons_drawn;

    #[test]
    fn every_icon_is_given_by_name_as_the_pages_draw_it() {
        let icons = icons_drawn();
        let calendar = icons.line.iter().find(|i| i.name == "Calendar").unwrap();
        check!(calendar.svg.starts_with("<svg class=\"line-icon \""));
        check!(!calendar.solid);
        check!(icons.line.iter().any(|i| i.name == "Locate" && i.solid));
        let names: Vec<_> = icons.social.iter().map(|i| i.name).collect();
        check!(
            names
                == [
                    "Facebook",
                    "Instagram",
                    "LinkedIn",
                    "YouTube",
                    "X",
                    "TikTok"
                ]
        );
    }
}
