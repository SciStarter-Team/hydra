//! The share widget's script, `GET /-widget/share.js`: the one copy of
//! `<scistarter-share>` that hydra's pages, orrery's pages and WordPress all
//! load (orrery sends the address on to here until the cutover).
//!
//! The widget is written in `share.js`, beside this file. What it shares
//! with the site's own pages isn't copied into it but put before it as it's
//! served, as `GENERATED`: the colour, font and focus tokens, read from the
//! site's stylesheets; the Share and Close icons and the networks' marks,
//! drawn by the site's own components; and SciStarter's accounts, from
//! [`crate::organization`]. So the widget can't drift from the site.

use std::sync::LazyLock;

use poem::{Response, handler, http::header};
use sailfish::TemplateOnce;
use serde::Serialize;

use super::Handles;
use crate::component::{line_icon::LineIcon, social_mark::SocialMark};

/// The widget itself.
const WIDGET: &str = include_str!("share.js");

/// The stylesheets the tokens are read from: the theme's colours and fonts,
/// and the focus ring every control is given.
const THEME: &str = include_str!("../../static/css/theme.css");
const FOCUS: &str = include_str!("../../static/css/elements/btn.css");

/// How long a browser or Cloudflare may keep the script before asking
/// again: short, so that a fix reaches WordPress pages soon.
const CACHE_CONTROL: &str = "public, max-age=300";

/// What the widget takes from the site's code.
#[derive(Serialize)]
struct Generated {
    /// A `:host` rule declaring the site's tokens.
    css: String,
    icons: Icons,
    marks: Marks,
    /// SciStarter's own accounts, which posts mention.
    site: Handles,
}

#[derive(Serialize)]
struct Icons {
    share: String,
    close: String,
}

#[derive(Serialize)]
struct Marks {
    facebook: String,
    instagram: String,
    linkedin: String,
    x: String,
}

/// The custom properties declared in `css`, in order, as (name, value),
/// leaving out any in a comment.
fn custom_properties(css: &str) -> Vec<(String, String)> {
    let mut uncommented = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        uncommented.push_str(&rest[..start]);
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    uncommented.push_str(rest);

    uncommented
        .split([';', '{', '}'])
        .filter_map(|declaration| {
            let (name, value) = declaration.trim().split_once(':')?;
            let name = name.trim();
            name.starts_with("--")
                .then(|| (name.to_string(), value.trim().to_string()))
        })
        .collect()
}

/// The `:host` rule declaring the site's colours, its body font and its
/// focus ring, in the order its sheets declare them, so that a later
/// declaration of a name wins here as it does on the site.
fn tokens() -> String {
    let theme = custom_properties(THEME)
        .into_iter()
        .filter(|(name, _)| name.starts_with("--color-") || name == "--font-sans");
    let focus = custom_properties(FOCUS)
        .into_iter()
        .filter(|(name, _)| name.starts_with("--focus-ring"));
    let declarations: String = theme
        .chain(focus)
        .map(|(name, value)| format!("{name}:{value};"))
        .collect();
    format!(":host{{{declarations}}}")
}

fn generated() -> Generated {
    let icon = |icon: LineIcon| icon.with_class("").render_once().expect("an icon renders");
    let mark = |mark: SocialMark| mark.with_class("").render_once().expect("a mark renders");
    Generated {
        css: tokens(),
        icons: Icons {
            share: icon(LineIcon::Share),
            close: icon(LineIcon::Close),
        },
        marks: Marks {
            facebook: mark(SocialMark::Facebook),
            instagram: mark(SocialMark::Instagram),
            linkedin: mark(SocialMark::LinkedIn),
            x: mark(SocialMark::X),
        },
        site: crate::organization::handles(),
    }
}

/// The script as served: the widget, in a scope of its own after what it
/// takes from the site, so that nothing of it is left on a page's `window`
/// but the element it defines.
static SCRIPT: LazyLock<String> = LazyLock::new(|| {
    let generated = serde_json::to_string(&generated()).expect("the generated values serialize");
    format!(
        "// SciStarter's share widget. https://scistarter.org/-widget/share.js\n\
         (() => {{\n\"use strict\";\nconst GENERATED = {generated};\n{WIDGET}\n}})();\n"
    )
});

/// GET `/-widget/share.js`. Any site may load it, WordPress pages above
/// all.
#[handler]
pub fn serve() -> Response {
    script()
}

/// The script's response.
fn script() -> Response {
    Response::builder()
        .content_type("text/javascript; charset=utf-8")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::CACHE_CONTROL, CACHE_CONTROL)
        .body(SCRIPT.as_str())
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn tokens_are_read_from_the_site_stylesheets() {
        let css = tokens();
        check!(css.starts_with(":host{"));
        check!(css.contains("--color-primary-action:#037F9B;"));
        check!(css.contains("--font-sans:Inter,"));
        check!(css.contains("--focus-ring:3px solid var(--color-primary-dark);"));
        check!(css.contains("--focus-ring-offset:2px;"));
        // Commented-out declarations aren't tokens.
        check!(!css.contains("#050067"));
        // Every name a token's value refers to is declared too.
        check!(css.contains("--color-primary-dark:"));
    }

    #[test]
    fn the_script_is_the_widget_after_what_it_takes_from_the_site() {
        let script = SCRIPT.as_str();
        check!(script.contains("const GENERATED = {\"css\":\":host{"));
        check!(script.contains(r#""site":{"x":"SciStarter","instagram":"scistarter","#));
        check!(script.contains("customElements.define(\"scistarter-share\""));
        check!(script.trim_end().ends_with("})();"));
    }

    #[test]
    fn any_site_may_load_it_and_a_fix_reaches_them_soon() {
        let response = script();
        check!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN] == "*");
        check!(response.headers()[header::CACHE_CONTROL] == "public, max-age=300");
        check!(response.content_type() == Some("text/javascript; charset=utf-8"));
    }
}
