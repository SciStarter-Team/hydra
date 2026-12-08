//! The social networks' own marks, as Font Awesome draws them after each
//! network's official logo: the one copy of each, read from the vendored
//! Font Awesome files (static/fontawesome/svgs/brands, kept by vendor.sh), so
//! that the footer, the menu, the share controls and the design guide all
//! show the same mark. Each is a solid shape in the text's colour, hidden
//! from assistive technology: the link or button it sits in names the
//! network.

use sailfish::TemplateOnce;
use strum::{EnumIter, IntoStaticStr};

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, IntoStaticStr)]
pub enum SocialMark {
    Facebook,
    Instagram,
    LinkedIn,
    YouTube,
    /// The network that was Twitter: its X, not the bird.
    X,
    TikTok,
}

impl SocialMark {
    /// What the network is called.
    pub fn name(self) -> &'static str {
        self.into()
    }

    /// The vendored file the mark is drawn from.
    fn file(self) -> &'static str {
        match self {
            SocialMark::Facebook => {
                include_str!("../../static/fontawesome/svgs/brands/facebook.svg")
            }
            SocialMark::Instagram => {
                include_str!("../../static/fontawesome/svgs/brands/instagram.svg")
            }
            SocialMark::LinkedIn => {
                include_str!("../../static/fontawesome/svgs/brands/linkedin.svg")
            }
            SocialMark::YouTube => include_str!("../../static/fontawesome/svgs/brands/youtube.svg"),
            SocialMark::X => include_str!("../../static/fontawesome/svgs/brands/x-twitter.svg"),
            SocialMark::TikTok => include_str!("../../static/fontawesome/svgs/brands/tiktok.svg"),
        }
    }

    /// The mark's grid, as its file's `viewBox` gives it.
    fn view_box(self) -> &'static str {
        let file = self.file();
        let start = file.find(r#"viewBox=""#).expect("a mark has a viewBox") + 9;
        let len = file[start..].find('"').expect("its viewBox ends");
        &file[start..start + len]
    }

    /// The mark's drawing: what its file's `<svg>` holds, licence included,
    /// less the colour its file gives each shape, so that they take the
    /// colour the `<svg>` is given.
    fn drawing(self) -> String {
        let file = self.file();
        let start = file.find('>').expect("a mark's <svg> opens") + 1;
        let end = file.rfind("</svg>").expect("a mark's <svg> closes");
        file[start..end].replace(r#" fill="currentColor""#, "")
    }

    /// The mark, with `class` on its `<svg>`.
    pub fn with_class(self, class: &'static str) -> Mark {
        Mark { mark: self, class }
    }
}

/// A mark to draw.
#[derive(TemplateOnce)]
#[template(path = "site/social_mark.stpl.html")]
pub struct Mark {
    mark: SocialMark,
    class: &'static str,
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use sailfish::TemplateOnce;
    use strum::IntoEnumIterator;

    use super::SocialMark;

    #[test]
    fn every_mark_is_drawn_from_its_file() {
        for mark in SocialMark::iter() {
            let (view_box, drawing) = (mark.view_box(), mark.drawing());
            check!(view_box.starts_with("0 0 "), "{mark:?}");
            check!(drawing.contains("<path"), "{mark:?}");
            check!(!drawing.contains("<svg"), "{mark:?}");
            check!(!drawing.contains("fill="), "{mark:?}");
        }
    }

    #[test]
    fn a_mark_is_a_shape_in_the_text_colour_hidden_from_assistive_technology() {
        let html = SocialMark::X.with_class("w-4 h-4").render_once().unwrap();
        check!(
            html.starts_with(
                r#"<svg class="social-mark w-4 h-4" viewBox="0 0 448 512" width="1em" height="1em" fill="currentColor""#
            )
        );
        check!(html.contains(r#"aria-hidden="true" focusable="false""#));
        check!(html.ends_with("</svg>"));
    }
}
