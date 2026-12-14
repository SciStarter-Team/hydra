//! The styles of an editor's page: Tailwind's utilities, built for each page
//! when it is saved, on top of the site's own stylesheet.
//!
//! The site's stylesheet holds only the utilities its own templates and
//! safelist use, so a page written with any other would show unstyled. So a
//! page's classes are built into a stylesheet of its own when it is saved,
//! against the site's theme, by the same Tailwind that built the site's: an
//! assistant writes Tailwind as it knows how, and colours, sizes and spacing
//! still come from the theme. Its rules are in the `page` layer, after the
//! site's own (`hydra`), so that a utility on an element beats a component
//! rule there, as it does on the site's own pages.
//!
//! What is refused instead: arbitrary values (`bg-[#123456]`, `p-[13px]`),
//! which would step outside the theme, and any class neither stylesheet
//! defines, which would do nothing ([`unknown_classes`]).

use std::{collections::BTreeSet, path::PathBuf, sync::LazyLock, time::Duration};

use anyhow::{Context as _, Error, anyhow, bail};
use cssparser::{ParseError, Parser, ParserInput, Token};

/// What a page's build imports, besides its classes: Tailwind's theme and
/// the site's, for reference only (their values are already on the page,
/// from the site's stylesheet), the site's own variants and utilities, and
/// Tailwind's utilities, into the `page` layer.
const INPUT: &str = r#"@layer page;
@import "tailwindcss/theme.css" theme(reference);
@import "./theme.css" theme(reference);
@import "tailwindcss/utilities.css" layer(page) source(none);
@import "./vocabulary.css";
@source "./classes.txt";
"#;

/// The site's theme, as the site's stylesheet is built with it.
const THEME: &str = include_str!("../../static/css/theme.css");

/// The site's own variants and utilities.
const VOCABULARY: &str = include_str!("../../static/css/vocabulary.css");

/// How long a build may take. One takes tens of milliseconds.
const BUILD_TIMEOUT: Duration = Duration::from_secs(20);

/// The stylesheet for a page whose elements carry `classes`: the rules of
/// Tailwind's utilities among them, in the `page` layer. Empty when none of
/// them is one.
pub async fn build(classes: &BTreeSet<String>) -> Result<String, Error> {
    if classes.is_empty() {
        return Ok(String::new());
    }

    let directory = tempfile::tempdir().context("making a directory to build a page's styles")?;
    let input = directory.path().join("page.css");

    std::fs::write(&input, INPUT)?;
    std::fs::write(directory.path().join("theme.css"), THEME)?;
    std::fs::write(directory.path().join("vocabulary.css"), VOCABULARY)?;
    // One class to a line: Tailwind is shown the classes and nothing else, so
    // that no word of the page's text is taken for one.
    std::fs::write(
        directory.path().join("classes.txt"),
        classes.iter().cloned().collect::<Vec<_>>().join("\n"),
    )?;

    let output = tokio::time::timeout(
        BUILD_TIMEOUT,
        tokio::process::Command::new(tailwindcss())
            .arg("--minify")
            .arg("--input")
            .arg(&input)
            .current_dir(directory.path())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| anyhow!("building the page's styles took too long"))?
    .with_context(|| format!("running {}", tailwindcss().display()))?;

    if !output.status.success() {
        bail!(
            "building the page's styles failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }

    let css = String::from_utf8(output.stdout)?;

    // The banner comment is all there is when no class was a utility.
    Ok(if classes_in(&css).is_empty() {
        String::new()
    } else {
        css
    })
}

/// The Tailwind to build with: the one deployed beside the frontend's own
/// executable, or failing that the one on the `PATH` (in development).
fn tailwindcss() -> PathBuf {
    static FOUND: LazyLock<PathBuf> = LazyLock::new(|| {
        std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("tailwindcss")))
            .filter(|beside| beside.is_file())
            .unwrap_or_else(|| PathBuf::from("tailwindcss"))
    });

    FOUND.clone()
}

/// The version a stylesheet's banner names (`tailwindcss v4.3.5`).
fn version_in(css: &str) -> Option<&str> {
    let start = css.find("tailwindcss v")? + "tailwindcss ".len();
    let rest = &css[start..];
    let end = rest.find(char::is_whitespace)?;
    Some(&rest[..end])
}

/// Check, when the frontend starts, that pages can be built: that Tailwind
/// is there, and is the version that built the site's stylesheet, without
/// which a page's utilities could differ from the site's own.
pub async fn check_installation() -> Result<(), Error> {
    let css = build(&BTreeSet::from(["block".to_string()])).await?;

    let site = version_in(site_stylesheet())
        .ok_or_else(|| anyhow!("the site's stylesheet names no Tailwind version"))?;
    let here =
        version_in(&css).ok_or_else(|| anyhow!("{} names no version", tailwindcss().display()))?;

    if site != here {
        bail!(
            "{} is Tailwind {here}, but the site's stylesheet was built by {site}",
            tailwindcss().display()
        );
    }

    Ok(())
}

/// The site's own stylesheet, as this frontend serves it.
fn site_stylesheet() -> &'static str {
    static STYLESHEET: LazyLock<String> = LazyLock::new(|| {
        crate::Static::get("css/style.css")
            .map(|file| String::from_utf8_lossy(&file.data).into_owned())
            .unwrap_or_default()
    });

    &STYLESHEET
}

/// Every class the site's own stylesheet gives a rule.
pub fn site_classes() -> &'static BTreeSet<String> {
    static CLASSES: LazyLock<BTreeSet<String>> = LazyLock::new(|| classes_in(site_stylesheet()));

    &CLASSES
}

/// Every class a selector of `css` names.
pub fn classes_in(css: &str) -> BTreeSet<String> {
    let mut input = ParserInput::new(css);
    let mut parser = Parser::new(&mut input);
    let mut classes = BTreeSet::new();

    collect_classes(&mut parser, &mut classes);

    classes
}

/// Gather the classes in what `parser` reads, and in every block within it.
/// A class is a `.` followed directly by a name; nowhere else in CSS do those
/// two tokens meet (a number such as `.5` is one token, and a URL another).
fn collect_classes(parser: &mut Parser, classes: &mut BTreeSet<String>) {
    let mut after_dot = false;

    while let Ok(token) = parser.next_including_whitespace_and_comments() {
        let token = token.clone();
        let dot = matches!(token, Token::Delim('.'));

        match token {
            Token::Ident(name) if after_dot => {
                classes.insert(name.to_string());
            }
            Token::CurlyBracketBlock
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::Function(_) => {
                let _ = parser.parse_nested_block(|nested| {
                    collect_classes(nested, classes);
                    Ok::<(), ParseError<()>>(())
                });
            }
            _ => {}
        }

        after_dot = dot;
    }
}

/// Whether `class` is a Tailwind arbitrary value or property, which steps
/// outside the theme.
pub fn is_arbitrary(class: &str) -> bool {
    class.contains('[') || class.contains(']')
}

/// Those of `classes` that neither the site's stylesheet nor the page's own
/// (`page_css`) gives a rule, and that `also_known` does not accept: classes
/// that would do nothing.
pub fn unknown_classes<'a>(
    classes: &'a BTreeSet<String>,
    page_css: &str,
    also_known: impl Fn(&str) -> bool,
) -> Vec<&'a str> {
    let page = classes_in(page_css);

    classes
        .iter()
        .map(String::as_str)
        .filter(|class| {
            !site_classes().contains(*class) && !page.contains(*class) && !also_known(class)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn classes_are_read_from_selectors_unescaped() {
        let classes = classes_in(
            r#"@layer page{.p-4{padding:calc(var(--spacing)*4)}@media (width>=48rem){.md\:grid-cols-3{grid-template-columns:repeat(3,minmax(0,1fr))}}.x:is(:where(.ss-card.done) *){opacity:.5;background:url(a.png)}}"#,
        );

        check!(
            classes
                == BTreeSet::from(
                    ["p-4", "md:grid-cols-3", "x", "ss-card", "done"].map(String::from)
                )
        );
    }

    #[test]
    fn arbitrary_values_are_recognized() {
        check!(is_arbitrary("bg-[#123456]"));
        check!(is_arbitrary("[mask-type:luminance]"));
        check!(!is_arbitrary("md:grid-cols-3"));
    }

    #[test]
    fn the_version_is_read_from_the_banner() {
        check!(version_in("/*! tailwindcss v4.3.5 | MIT License */") == Some("v4.3.5"));
        check!(version_in(".a{}").is_none());
    }

    /// A page's utilities are built in the page layer, against the site's
    /// theme, with the site's own variants. Needs Tailwind installed, as the
    /// frontend does.
    #[tokio::test]
    async fn a_page_is_built_with_the_site_theme_and_vocabulary() {
        let classes = BTreeSet::from(
            ["md:grid-cols-3", "text-primary", "ghost", "not-a-utility"].map(String::from),
        );

        let css = build(&classes).await.unwrap();

        check!(css.contains("@layer page"));
        check!(css.contains("--color-primary"));
        let built = classes_in(&css);
        check!(built.contains("md:grid-cols-3"));
        check!(built.contains("ghost"));
        check!(!built.contains("not-a-utility"));
    }

    #[tokio::test]
    async fn a_page_without_utilities_has_no_stylesheet() {
        let css = build(&BTreeSet::from(["ss-cta".to_string()]))
            .await
            .unwrap();

        check!(css.is_empty());
    }
}
