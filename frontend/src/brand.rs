//! The brand page, `/brand`, as orrery's `src/brand.rs`: SciStarter's logos,
//! to download, its colors and its typefaces.

use poem::{Response, handler, http::StatusCode};
use sailfish::TemplateOnce;

use crate::{
    component::{
        Head,
        detail_page::{PageHead, page_response},
    },
    middleware::authorization::Authenticated,
};

/// Where the page is.
pub const PATH: &str = "/brand";

/// Where the logos are: each as an SVG and as a PNG.
const LOGOS: &str = "/-static/img/logo";

/// What a logo is made to be set on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backdrop {
    Light,
    Dark,
}

impl Backdrop {
    fn class(self) -> &'static str {
        match self {
            Backdrop::Light => "brand__preview",
            Backdrop::Dark => "brand__preview brand__preview--dark",
        }
    }
}

/// One version of a logo.
pub struct Logo {
    /// What its files are named, before the `.svg` or `.png`.
    pub file: &'static str,
    title: &'static str,
    backdrop: Backdrop,

    /// The PNG's size, in pixels.
    pub width: u32,
    pub height: u32,
}

impl Logo {
    fn svg(&self) -> String {
        format!("{LOGOS}/svg/{}.svg", self.file)
    }

    fn png(&self) -> String {
        format!("{LOGOS}/png/{}.png", self.file)
    }
}

/// The logo in the site's header, and the one search engines are told of.
pub const MAIN: Logo = Logo {
    file: "Standard__tagline-dark",
    title: "With tagline, for light backgrounds",
    backdrop: Backdrop::Light,
    width: 1500,
    height: 535,
};

/// The versions of one logo.
struct LogoGroup {
    title: &'static str,

    /// What each of its logos' titles is a version of, in an `alt`.
    noun: &'static str,
    logos: &'static [Logo],
}

const LOGO_GROUPS: &[LogoGroup] = &[
    LogoGroup {
        title: "Main logo",
        noun: "SciStarter logo",
        logos: &[
            MAIN,
            Logo {
                file: "Standard__no-tagline",
                title: "Without tagline, for light backgrounds",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 359,
            },
            Logo {
                file: "Standard__tagline-white",
                title: "With tagline, for dark backgrounds",
                backdrop: Backdrop::Dark,
                width: 1500,
                height: 535,
            },
            Logo {
                file: "Standard__no-tagline__for-dark-bg",
                title: "Without tagline, for dark backgrounds",
                backdrop: Backdrop::Dark,
                width: 1500,
                height: 359,
            },
        ],
    },
    LogoGroup {
        title: "One-color logo",
        noun: "SciStarter logo",
        logos: &[
            Logo {
                file: "Black__tagline",
                title: "Black, with tagline",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 535,
            },
            Logo {
                file: "Black__no-tagline",
                title: "Black, without tagline",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 359,
            },
            Logo {
                file: "White__tagline",
                title: "White, with tagline",
                backdrop: Backdrop::Dark,
                width: 1500,
                height: 535,
            },
            Logo {
                file: "White__no-tagline",
                title: "White, without tagline",
                backdrop: Backdrop::Dark,
                width: 1500,
                height: 359,
            },
        ],
    },
    LogoGroup {
        title: "Stacked logo",
        noun: "Stacked SciStarter logo",
        logos: &[
            Logo {
                file: "Social__standard__transparent-bg",
                title: "Full color, transparent background",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 1500,
            },
            Logo {
                file: "Social__standard__white-bg",
                title: "Full color, white background",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 1500,
            },
            Logo {
                file: "Social__standard__indigo-bg",
                title: "Full color, indigo background",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 1500,
            },
            Logo {
                file: "Social__black__transparent-bg",
                title: "Black, transparent background",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 1500,
            },
            Logo {
                file: "Social__white__transparent-bg",
                title: "White, transparent background",
                backdrop: Backdrop::Dark,
                width: 1500,
                height: 1500,
            },
        ],
    },
    LogoGroup {
        title: "Molecule",
        noun: "SciStarter molecule",
        logos: &[
            Logo {
                file: "molecule",
                title: "For light backgrounds",
                backdrop: Backdrop::Light,
                width: 1500,
                height: 756,
            },
            Logo {
                file: "molecule__for-dark-bg",
                title: "For dark backgrounds",
                backdrop: Backdrop::Dark,
                width: 1500,
                height: 756,
            },
        ],
    },
];

/// A color of the main logo.
struct Color {
    name: &'static str,
    red: u8,
    green: u8,
    blue: u8,

    /// The inks that print it, as percentages: the RGB converted to US web
    /// coated stock (SWOP), relative colorimetric with black point
    /// compensation, as the CMYK codes of the 2020 logo's guide were.
    cmyk: [u8; 4],
}

impl Color {
    fn hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.red, self.green, self.blue)
    }

    fn rgb(&self) -> String {
        format!("{}, {}, {}", self.red, self.green, self.blue)
    }

    fn cmyk(&self) -> String {
        let [cyan, magenta, yellow, black] = self.cmyk;
        format!("{cyan}, {magenta}, {yellow}, {black}")
    }
}

/// The main logo's colors, as its files give them.
const COLORS: &[Color] = &[
    Color {
        name: "Coral",
        red: 0xEE,
        green: 0x43,
        blue: 0x23,
        cmyk: [0, 89, 100, 0],
    },
    Color {
        name: "Light coral",
        red: 0xF5,
        green: 0x90,
        blue: 0x80,
        cmyk: [0, 54, 44, 0],
    },
    Color {
        name: "Teal",
        red: 0x00,
        green: 0xB1,
        blue: 0xD8,
        cmyk: [72, 9, 9, 0],
    },
    Color {
        name: "Light teal",
        red: 0x7E,
        green: 0xC6,
        blue: 0xDA,
        cmyk: [47, 5, 11, 0],
    },
    Color {
        name: "Indigo",
        red: 0x23,
        green: 0x28,
        blue: 0x4E,
        cmyk: [93, 89, 40, 39],
    },
];

/// A typeface SciStarter is set in.
struct Typeface {
    name: &'static str,

    /// Where to get it, free.
    google_fonts: &'static str,
    used_for: &'static str,
    weights: &'static str,

    /// The class its sample is set in it by (css/pages/brand.css).
    class: &'static str,
}

/// The design guide's typefaces.
const TYPEFACES: &[Typeface] = &[
    Typeface {
        name: "Barlow",
        google_fonts: "https://fonts.google.com/specimen/Barlow",
        used_for: "Page titles, section headings and large headlines. Not for paragraphs: it's narrow, which makes long text harder to read.",
        weights: "Bold (700)",
        class: "brand__sample--barlow",
    },
    Typeface {
        name: "Inter",
        google_fonts: "https://fonts.google.com/specimen/Inter",
        used_for: "Everything else: paragraphs, smaller headings, buttons, labels and captions.",
        weights: "Regular (400) for text, Medium (500) for tags, Semibold (600) for labels and buttons, Bold (700) for headings and emphasis, Italic for titles of works",
        class: "brand__sample--inter",
    },
];

/// How one kind of text is set.
struct TextStyle {
    name: &'static str,
    typeface: &'static str,
    weight: &'static str,

    /// In pixels.
    size: &'static str,

    /// In pixels on phones, where it differs.
    phone_size: Option<&'static str>,
    line_height: &'static str,

    /// The class that sets its own name in it (css/pages/brand.css).
    class: &'static str,
}

/// The design guide's text styles, largest first.
const TEXT_STYLES: &[TextStyle] = &[
    TextStyle {
        name: "Large headline",
        typeface: "Barlow",
        weight: "Bold",
        size: "54.9",
        phone_size: Some("38.4"),
        line_height: "1.11",
        class: "brand__text--display",
    },
    TextStyle {
        name: "Page title",
        typeface: "Barlow",
        weight: "Bold",
        size: "32",
        phone_size: Some("26"),
        line_height: "1.2",
        class: "brand__text--title",
    },
    TextStyle {
        name: "Section heading",
        typeface: "Barlow",
        weight: "Bold",
        size: "24",
        phone_size: None,
        line_height: "1.2",
        class: "brand__text--section",
    },
    TextStyle {
        name: "Subheading",
        typeface: "Inter",
        weight: "Bold",
        size: "20",
        phone_size: None,
        line_height: "1.2",
        class: "brand__text--subheading",
    },
    TextStyle {
        name: "Small heading",
        typeface: "Inter",
        weight: "Bold",
        size: "18",
        phone_size: None,
        line_height: "1.2",
        class: "brand__text--small-heading",
    },
    TextStyle {
        name: "Introduction",
        typeface: "Inter",
        weight: "Regular",
        size: "20",
        phone_size: None,
        line_height: "1.4",
        class: "brand__text--intro",
    },
    TextStyle {
        name: "Body text",
        typeface: "Inter",
        weight: "Regular",
        size: "18",
        phone_size: None,
        line_height: "1.6",
        class: "brand__text--body",
    },
    TextStyle {
        name: "Small text",
        typeface: "Inter",
        weight: "Regular",
        size: "16",
        phone_size: None,
        line_height: "1.5",
        class: "brand__text--small",
    },
    TextStyle {
        name: "Fine print",
        typeface: "Inter",
        weight: "Regular",
        size: "12.5",
        phone_size: None,
        line_height: "1.33",
        class: "brand__text--fine",
    },
];

#[derive(TemplateOnce)]
#[template(path = "pages/brand.stpl.html")]
struct BrandPage;

/// The brand page.
/// GET /brand
#[handler]
pub async fn page(Authenticated(user_info): Authenticated) -> poem::Result<Response> {
    let head = PageHead {
        title: "Brand Resources".to_owned(),
        description:
            "SciStarter's current logos, to download as SVG or PNG, and its brand colors and fonts."
                .to_owned(),
        image: String::new(),
        canonical: format!("https://{}{PATH}", env!("DOMAIN")),
        markdown: None,
        structured_data: Some(crate::organization::json_ld()),
        indexable: true,
    };

    page_response(BrandPage, Head::default(), head, PATH.to_owned(), user_info)
        .await
        .map_err(|e| poem::Error::from_string(e.to_string(), StatusCode::INTERNAL_SERVER_ERROR))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use assert2::check;

    use super::*;

    fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("static/img/logo")
    }

    fn logos() -> impl Iterator<Item = &'static Logo> {
        LOGO_GROUPS.iter().flat_map(|group| group.logos)
    }

    #[test]
    fn every_logo_offered_is_one_we_have() {
        for logo in logos() {
            check!(
                folder().join(format!("svg/{}.svg", logo.file)).exists(),
                "{}",
                logo.file
            );
            let png = std::fs::read(folder().join(format!("png/{}.png", logo.file))).unwrap();
            let size = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
            check!(
                (size(16), size(20)) == (logo.width, logo.height),
                "{}",
                logo.file
            );
        }
    }

    #[test]
    fn the_colors_are_the_main_logos() {
        let svg = std::fs::read_to_string(folder().join(format!("svg/{}.svg", MAIN.file)))
            .unwrap()
            .to_uppercase();
        for color in COLORS {
            check!(svg.contains(&color.hex()), "{}", color.name);
        }
        check!(COLORS[0].hex() == "#EE4323");
        check!(COLORS[0].rgb() == "238, 67, 35");
    }

    /// Besides the colors the page gives, the logos are drawn in white and
    /// black.
    #[test]
    fn every_logo_is_in_the_same_colors() {
        let mut known: Vec<String> = COLORS.iter().map(Color::hex).collect();
        known.extend(["#FFF", "#231F20"].map(String::from));

        for logo in logos() {
            let svg =
                std::fs::read_to_string(folder().join(format!("svg/{}.svg", logo.file))).unwrap();
            let fills: Vec<String> = svg
                .split("fill:")
                .skip(1)
                .filter_map(|rest| rest.split(';').next())
                .map(|fill| fill.trim().to_uppercase())
                .collect();
            check!(!fills.is_empty(), "{}", logo.file);
            for fill in fills {
                check!(known.contains(&fill), "{} in {}", fill, logo.file);
            }
        }
    }

    #[test]
    fn the_page_offers_every_logo_and_color() {
        let html = BrandPage.render_once().unwrap();
        for logo in logos() {
            check!(html.contains(&logo.svg()));
            check!(html.contains(&logo.png()));
        }
        for color in COLORS {
            check!(html.contains(&color.hex()));
            check!(html.contains(&color.cmyk()));
        }
    }

    #[test]
    fn the_page_shows_every_typeface_and_text_style_in_itself() {
        let html = BrandPage.render_once().unwrap();
        let css = include_str!("../static/css/pages/brand.css");
        for typeface in TYPEFACES {
            check!(html.contains(typeface.google_fonts));
            check!(html.contains(typeface.class));
            check!(css.contains(&format!(".{} {{", typeface.class)));
        }
        for style in TEXT_STYLES {
            check!(html.contains(style.class));
            check!(
                TYPEFACES
                    .iter()
                    .any(|typeface| typeface.name == style.typeface)
            );

            // Its sample is the size the page says it is.
            let size = format!("font-size: {}px;", style.phone_size.unwrap_or(style.size));
            let line_height = format!("line-height: {};", style.line_height);
            check!(
                css.split(&format!(".{} {{", style.class))
                    .skip(1)
                    .filter_map(|rest| rest.split('}').next())
                    .any(|rule| rule.contains(&size) && rule.contains(&line_height)),
                "{}",
                style.name
            );
            if style.phone_size.is_some() {
                check!(
                    css.contains(&format!(
                        ".{} {{ font-size: {}px; }}",
                        style.class, style.size
                    )),
                    "{}",
                    style.name
                );
            }
        }
    }
}
