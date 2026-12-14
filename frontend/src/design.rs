//! What the design pages (static/design) read from the code, or from
//! WordPress, rather than keep a copy of:
//!
//! - every icon the site draws, so that the icon guide shows, and gives out
//!   for pasting, the icons the pages actually use;
//! - the settings WordPress's editors pick from (its palette, its font
//!   sizes, its theme's own styles), so that the guide's WordPress steps name
//!   what an editor will find there, and say where WordPress and the site
//!   differ.

use std::{
    sync::{LazyLock, Mutex},
    time::Duration,
};

use anyhow::{Context, anyhow};
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Json, WithHeader},
};
use sailfish::TemplateOnce;
use serde::Serialize;
use serde_json::{Value, json};
use strum::IntoEnumIterator;

use crate::component::{line_icon::LineIcon, social_mark::SocialMark};

/// One icon, drawn as a page draws it.
#[derive(Debug, Serialize)]
pub(crate) struct DrawnIcon {
    pub name: &'static str,
    /// Whether it's a solid shape rather than lines.
    pub solid: bool,
    pub svg: String,
}

/// Every icon, in the order its set lists them.
#[derive(Debug, Serialize)]
pub(crate) struct Icons {
    /// The detail look's icons ([`LineIcon`]).
    pub line: Vec<DrawnIcon>,
    /// The social networks' marks ([`SocialMark`]).
    pub social: Vec<DrawnIcon>,
}

pub(crate) fn icons_drawn() -> Icons {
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

/// What WordPress's editors pick from, as its theme sets it in theme.json.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct WordPressSettings {
    /// The theme's directory name, which says which theme this is.
    theme: String,
    /// The palette, as `{slug, name, color}`.
    palette: Value,
    /// The font sizes an editor may pick, as `{slug, name, size}`. The theme
    /// allows no others.
    font_sizes: Value,
    /// The fonts an editor may pick, as `{slug, name}`.
    font_families: Value,
    /// Whether an editor may type a color of their own.
    custom_color: bool,
    /// Whether an editor may set a line height.
    line_height: bool,
    /// The content and wide widths.
    layout: Value,
    /// The theme's own styles: the body's type, and its elements' (headings,
    /// buttons) and blocks' looks.
    styles: Value,
}

/// The theme a WordPress page uses: the directory its stylesheet is in.
fn theme_of(page: &str) -> Option<&str> {
    const THEMES: &str = "/wp-content/themes/";
    let start = page.find(THEMES)? + THEMES.len();
    let name = &page[start..];
    let name = &name[..name.find('/')?];
    (!name.is_empty()).then_some(name)
}

/// The settings in a theme's `theme.json`.
fn settings_of(theme: &str, json: &Value) -> WordPressSettings {
    let settings = &json["settings"];
    let or_empty = |value: &Value| {
        if value.is_null() {
            Value::Array(Vec::new())
        } else {
            value.clone()
        }
    };
    WordPressSettings {
        theme: theme.to_string(),
        palette: or_empty(&settings["color"]["palette"]),
        font_sizes: or_empty(&settings["typography"]["fontSizes"]),
        // Only what an editor sees: the font's files and stacks are the
        // theme's business.
        font_families: Value::Array(
            settings["typography"]["fontFamilies"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|family| json!({"slug": family["slug"], "name": family["name"]}))
                .collect(),
        ),
        // theme.json's defaults: a custom color is allowed unless the theme
        // says not; a line height only where the theme asks for it, itself
        // or through its appearance tools.
        custom_color: settings["color"]["custom"].as_bool().unwrap_or(true),
        line_height: settings["typography"]["lineHeight"]
            .as_bool()
            .or_else(|| settings["appearanceTools"].as_bool())
            .unwrap_or(false),
        layout: settings["layout"].clone(),
        styles: json["styles"].clone(),
    }
}

/// Fetches the settings from WordPress: its home page names the theme, and
/// the theme's theme.json holds them.
async fn fetch_wordpress_settings() -> anyhow::Result<WordPressSettings> {
    use crate::wordpress::PAGES_ORIGIN;
    let home = crate::ssrf::guarded_get(&format!("{PAGES_ORIGIN}/"))
        .await?
        .error_for_status()?
        .text()
        .await?;
    let theme = theme_of(&home).ok_or_else(|| anyhow!("WordPress's home page names no theme"))?;
    let json: Value = crate::ssrf::guarded_get(&format!(
        "{PAGES_ORIGIN}/wp-content/themes/{theme}/theme.json"
    ))
    .await?
    .error_for_status()?
    .json()
    .await
    .context("the theme's theme.json")?;
    Ok(settings_of(theme, &json))
}

/// How long WordPress's settings are kept before they're read again: the
/// guide should catch up with a change to the theme within minutes.
const WORDPRESS_SETTINGS_KEPT: Duration = Duration::from_secs(600);

static WORDPRESS_SETTINGS: LazyLock<Mutex<crate::lru_cache::LruCache<WordPressSettings>>> =
    LazyLock::new(|| Mutex::new(crate::lru_cache::LruCache::new(1, WORDPRESS_SETTINGS_KEPT)));

/// GET `/-design/wordpress.json`: what WordPress's editors pick from, for the
/// guide's WordPress steps. Read from WordPress, which a page on this site
/// can't fetch for itself.
#[handler]
pub async fn wordpress() -> Response {
    const KEY: &str = "settings";
    let cached = WORDPRESS_SETTINGS.lock().unwrap().get(KEY);
    let settings = match cached {
        Some(settings) => settings,
        None => match fetch_wordpress_settings().await {
            Ok(settings) => {
                WORDPRESS_SETTINGS
                    .lock()
                    .unwrap()
                    .insert(KEY.to_string(), settings.clone());
                settings
            }
            Err(error) => {
                tracing::warn!("reading WordPress's settings: {error:#}");
                return StatusCode::BAD_GATEWAY.into_response();
            }
        },
    };
    Json(settings)
        .with_header("Cache-Control", "public, max-age=600")
        .into_response()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::{icons_drawn, json, settings_of, theme_of};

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

    #[test]
    fn the_theme_is_the_one_its_stylesheet_is_in() {
        let page = r#"<link rel='stylesheet' href='https://pages.scistarter.org/wp-content/themes/scistarter2025-v2/style.css?ver=1' />"#;
        check!(theme_of(page) == Some("scistarter2025-v2"));
        check!(theme_of("<p>No theme here</p>") == None);
    }

    #[test]
    fn the_settings_are_what_theme_json_gives_editors() {
        let theme = json!({
            "settings": {
                "color": {
                    "custom": true,
                    "palette": [{"slug": "primary-action", "name": "Primary-Action", "color": "#037F9B"}]
                },
                "typography": {
                    "customFontSize": false,
                    "lineHeight": false,
                    "fontSizes": [{"slug": "regular", "name": "Regular", "size": "1.125rem"}],
                    "fontFamilies": [{
                        "slug": "inter",
                        "name": "Inter",
                        "fontFamily": "Inter, sans-serif",
                        "fontFace": [{"src": ["file:./fonts/inter.woff2"]}]
                    }]
                },
                "layout": {"contentSize": "960px", "wideSize": "1280px"}
            },
            "styles": {"blocks": {"core/button": {"border": {"radius": "0"}}}}
        });
        let settings = settings_of("scistarter2025-v2", &theme);
        check!(settings.palette[0]["name"] == "Primary-Action");
        check!(settings.font_sizes[0]["size"] == "1.125rem");
        check!(settings.font_families == json!([{"slug": "inter", "name": "Inter"}]));
        check!(settings.custom_color);
        check!(!settings.line_height);
        check!(settings.layout["wideSize"] == "1280px");
        check!(settings.styles["blocks"]["core/button"]["border"]["radius"] == "0");

        // A theme that sets nothing leaves editors theme.json's defaults.
        let bare = settings_of("bare", &json!({}));
        check!(bare.palette == json!([]));
        check!(bare.font_families == json!([]));
        check!(bare.custom_color);
        check!(!bare.line_height);
        let tooled = settings_of("tooled", &json!({"settings": {"appearanceTools": true}}));
        check!(tooled.line_height);
    }
}
