//! What an editor's page may be written with, checked when it is saved.
//!
//! The HTML comes from an assistant, which reads things on the editor's
//! behalf: a web page, an email, a document. Any of those could carry text
//! written to steer it into putting a script on a page every visitor loads.
//! So a page holds only what is listed here, and the list holds nothing that
//! runs: no scripts, no event handlers, no `javascript:` links, no frames
//! but YouTube's (which the site turns into previews anyway), no forms, no
//! styles of its own. A page breaking the rule is refused with each thing
//! that broke it named, rather than quietly changed, so that the assistant
//! learns and nothing an editor wrote silently disappears; what is kept is
//! then cleaned again ([`clean`]) by the same list, in case the check ever
//! misses something the cleaner does not.

use std::collections::{BTreeMap, BTreeSet};

use scraper::{Html, Node};

use super::condition::{self, Condition};
use crate::video::YouTubeVideo;
use crate::widget;

/// The element a widget is placed with.
pub const WIDGET_ELEMENT: &str = "ss-widget";

/// The elements of HTML a page may use.
pub(super) const HTML_ELEMENTS: &[&str] = &[
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "blockquote",
    "br",
    "button",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "iframe",
    "img",
    "ins",
    "kbd",
    "li",
    "mark",
    "nav",
    "ol",
    "p",
    "picture",
    "pre",
    "q",
    "s",
    "samp",
    "section",
    "small",
    "source",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
    "wbr",
    WIDGET_ELEMENT,
];

/// The elements of SVG a page may use: enough to draw an icon.
pub(super) const SVG_ELEMENTS: &[&str] = &[
    "svg", "g", "path", "circle", "ellipse", "line", "polyline", "polygon", "rect", "title",
];

/// Attributes any element may carry. `aria-*` and `data-*` are allowed as
/// well ([`ATTRIBUTE_PREFIXES`]).
const GENERIC_ATTRIBUTES: &[&str] = &[
    "class", "id", "title", "lang", "dir", "role", "hidden", "tabindex",
];

const ATTRIBUTE_PREFIXES: &[&str] = &["aria-", "data-"];

/// Attributes particular elements may carry.
const ELEMENT_ATTRIBUTES: &[(&str, &[&str])] = &[
    ("a", &["href", "target", "rel", "download", "hreflang"]),
    (
        "img",
        &[
            "src", "srcset", "sizes", "alt", "width", "height", "loading", "decoding",
        ],
    ),
    (
        "source",
        &["srcset", "sizes", "media", "type", "width", "height"],
    ),
    (
        "iframe",
        &[
            "src",
            "width",
            "height",
            "allow",
            "allowfullscreen",
            "loading",
            "frameborder",
            "referrerpolicy",
        ],
    ),
    ("td", &["colspan", "rowspan", "headers"]),
    ("th", &["colspan", "rowspan", "headers", "scope", "abbr"]),
    ("col", &["span"]),
    ("colgroup", &["span"]),
    ("ol", &["start", "reversed", "type"]),
    ("li", &["value"]),
    ("time", &["datetime"]),
    ("details", &["open", "name"]),
    ("blockquote", &["cite"]),
    ("q", &["cite"]),
    ("del", &["cite", "datetime"]),
    ("ins", &["cite", "datetime"]),
    ("button", &["type"]),
];

/// Attributes of the SVG elements: shapes and how they are drawn.
const SVG_ATTRIBUTES: &[&str] = &[
    "viewBox",
    "viewbox",
    "xmlns",
    "width",
    "height",
    "fill",
    "fill-rule",
    "fill-opacity",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-opacity",
    "stroke-dasharray",
    "clip-rule",
    "opacity",
    "transform",
    "d",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "points",
    "focusable",
    "preserveAspectRatio",
    "preserveaspectratio",
];

/// What a check of a page's HTML found.
#[derive(Debug, Default)]
pub struct Checked {
    /// Every class an element carries, conditions aside.
    pub classes: BTreeSet<String>,
    /// The conditions parts of the page are shown under.
    pub conditions: BTreeSet<Condition>,
    /// What must be put right before the page can be saved.
    pub problems: Vec<String>,
    /// What is worth putting right, which does not stop it being saved.
    pub advice: Vec<String>,
}

/// Check `html`, the body of a page, against what a page may hold.
pub fn check(html: &str) -> Checked {
    let fragment = Html::parse_fragment(html);
    let mut checked = Checked::default();
    let mut problems = Problems::default();
    let mut headings = Vec::new();
    let mut images_without_alt = 0;

    for node in fragment.root_element().descendants() {
        let Node::Element(element) = node.value() else {
            continue;
        };
        let name = element.name();

        // The parser's own wrapper.
        if node.id() == fragment.root_element().id() {
            continue;
        }

        let svg = &*element.name.ns == "http://www.w3.org/2000/svg";
        let known = if svg {
            SVG_ELEMENTS.contains(&name)
        } else {
            HTML_ELEMENTS.contains(&name)
        };
        if !known {
            problems.element(name);
            continue;
        }

        let is_widget = name == WIDGET_ELEMENT;
        let mut params = Vec::new();

        for (attribute, value) in element.attrs() {
            if is_widget {
                if attribute == "name" {
                    continue;
                }
                if is_widget_param(attribute) {
                    params.push((attribute.to_string(), value.to_string()));
                    continue;
                }
            }

            if !attribute_allowed(name, attribute, svg) {
                problems.attribute(name, attribute);
                continue;
            }

            match (name, attribute) {
                ("a", "href") => {
                    if let Err(problem) = check_link(value) {
                        checked.problems.push(problem);
                    }
                }
                ("img", "src") => {
                    if let Err(problem) = check_picture(value) {
                        checked.problems.push(problem);
                    }
                }
                ("img" | "source", "srcset") => {
                    for candidate in value.split(',') {
                        let url = candidate.split_whitespace().next().unwrap_or("");
                        if let Err(problem) = check_picture(url) {
                            checked.problems.push(problem);
                        }
                    }
                }
                ("iframe", "src") => {
                    if YouTubeVideo::from_url(value).is_none() {
                        checked.problems.push(format!(
                            "The frame showing {value} is not allowed: the only frames a page \
                             may hold are YouTube videos, shown with YouTube's own embed code."
                        ));
                    }
                }
                ("button", "type") if value != "button" => {
                    checked.problems.push(
                        "A button must be type=\"button\": a page has no forms to submit.".into(),
                    );
                }
                (_, "class") => sort_classes(value, &mut checked),
                _ => {}
            }
        }

        if name == "iframe" && element.attr("src").is_none() {
            checked
                .problems
                .push("A frame must show a YouTube video, given as its src.".into());
        }

        if is_widget {
            check_widget(element.attr("name"), &params, &mut checked);
        }

        if name == "img" && element.attr("alt").is_none() {
            images_without_alt += 1;
        }

        if let Some(level) = name
            .strip_prefix('h')
            .and_then(|level| level.parse::<u8>().ok())
            .filter(|level| (1..=6).contains(level))
        {
            headings.push(level);
        }
    }

    checked.problems.extend(problems.describe());
    checked.advice.extend(heading_advice(&headings));
    if images_without_alt > 0 {
        checked.advice.push(format!(
            "{images_without_alt} picture(s) have no alt text. Describe each for people who \
             can't see it, or give alt=\"\" to one that is only decoration."
        ));
    }

    checked
}

/// Whether `attribute` of a widget's element is one of the widget's
/// parameters, rather than its name or an attribute any element may carry.
pub fn is_widget_param(attribute: &str) -> bool {
    attribute != "name"
        && !GENERIC_ATTRIBUTES.contains(&attribute)
        && !ATTRIBUTE_PREFIXES
            .iter()
            .any(|prefix| attribute.starts_with(prefix))
}

/// Whether element `name` may carry `attribute`.
fn attribute_allowed(name: &str, attribute: &str, svg: bool) -> bool {
    GENERIC_ATTRIBUTES.contains(&attribute)
        || ATTRIBUTE_PREFIXES
            .iter()
            .any(|prefix| attribute.starts_with(prefix))
        || if svg {
            SVG_ATTRIBUTES.contains(&attribute)
        } else {
            ELEMENT_ATTRIBUTES
                .iter()
                .any(|(element, attributes)| *element == name && attributes.contains(&attribute))
        }
}

/// The elements and attributes a page used that it may not, each named once.
#[derive(Default)]
struct Problems {
    elements: BTreeSet<String>,
    attributes: BTreeMap<String, BTreeSet<String>>,
}

impl Problems {
    fn element(&mut self, name: &str) {
        self.elements.insert(name.to_string());
    }

    fn attribute(&mut self, element: &str, attribute: &str) {
        self.attributes
            .entry(attribute.to_string())
            .or_default()
            .insert(element.to_string());
    }

    fn describe(self) -> Vec<String> {
        let mut problems = Vec::new();

        for element in self.elements {
            problems.push(match element.as_str() {
                "script" | "noscript" => {
                    "<script> is not allowed: a page may not carry scripts. Interactive parts \
                     come from the site's own components and widgets."
                        .to_string()
                }
                "style" | "link" => format!(
                    "<{element}> is not allowed: style a page with the site's classes and \
                     Tailwind utilities, which are built for it when it is saved."
                ),
                "form" | "input" | "select" | "textarea" | "option" => format!(
                    "<{element}> is not allowed: a page has no forms of its own. Link to the \
                     site's forms instead."
                ),
                _ => format!("<{element}> is not allowed on a page."),
            });
        }

        for (attribute, elements) in self.attributes {
            let on = elements
                .iter()
                .map(|element| format!("<{element}>"))
                .collect::<Vec<_>>()
                .join(", ");
            problems.push(if attribute == "style" {
                format!(
                    "The style attribute (on {on}) is not allowed: use classes, so the page \
                     keeps to the site's design."
                )
            } else if attribute.starts_with("on") {
                format!(
                    "The {attribute} attribute (on {on}) is not allowed: a page may not run \
                     scripts."
                )
            } else {
                format!("The {attribute} attribute is not allowed on {on}.")
            });
        }

        problems
    }
}

/// File the classes of one element: conditions apart, and arbitrary values
/// the site does not already use refused.
fn sort_classes(value: &str, checked: &mut Checked) {
    for class in value.split_whitespace() {
        if condition::is_condition_class(class) {
            match Condition::from_class(class) {
                Ok(condition) => {
                    checked.conditions.insert(condition);
                }
                Err(problem) => checked.problems.push(problem),
            }
            continue;
        }

        if super::style::is_arbitrary(class) && !super::style::site_classes().contains(class) {
            checked.problems.push(format!(
                "{class} is an arbitrary value, which steps outside the site's design. Use the \
                 theme's own colours, sizes and spacing (as in text-primary, p-4, max-w-3xl)."
            ));
            continue;
        }

        checked.classes.insert(class.to_string());
    }
}

/// Refuse a link no visitor should be sent along.
fn check_link(href: &str) -> Result<(), String> {
    let href = href.trim();

    if href.starts_with('/') && !href.starts_with("//")
        || href.starts_with('#')
        || href.starts_with('?')
    {
        return Ok(());
    }

    match url::Url::parse(href) {
        Ok(url) if matches!(url.scheme(), "https" | "http" | "mailto" | "tel") => Ok(()),
        _ => Err(format!(
            "The link to {href} is not allowed: a link goes to a web address (https://…), a \
             page of this site (/…), an email address (mailto:…) or a phone number (tel:…)."
        )),
    }
}

/// Refuse a picture not kept by SciStarter.
pub(super) fn check_picture(src: &str) -> Result<(), String> {
    let src = src.trim();

    if src.starts_with('/') && !src.starts_with("//") {
        return Ok(());
    }

    match url::Url::parse(src) {
        Ok(url)
            if url.scheme() == "https"
                && url.host_str().is_some_and(crate::thumbnail::is_our_host) =>
        {
            Ok(())
        }
        _ => Err(format!(
            "The picture {src} is not kept by SciStarter. Pictures on a page must come from \
             the editors' image library: upload it there, then use the address the library \
             gives it."
        )),
    }
}

/// Refuse a widget that isn't one, or is given parameters it can't use.
fn check_widget(name: Option<&str>, params: &[(String, String)], checked: &mut Checked) {
    let Some(name) = name else {
        checked.problems.push(format!(
            "Each <{WIDGET_ELEMENT}> must name its widget, as name=\"…\"."
        ));
        return;
    };

    let Some(widget) = widget::lookup(name) else {
        let known: Vec<&str> = widget::all().iter().map(|widget| widget.name()).collect();
        checked.problems.push(format!(
            "There is no widget called {name}. The widgets are: {}.",
            known.join(", ")
        ));
        return;
    };

    if let Err(problem) = widget.check(widget::WidgetParams::new(params)) {
        checked.problems.push(problem);
    }
}

/// Advice on a page's headings, `levels` in the order they come.
fn heading_advice(levels: &[u8]) -> Vec<String> {
    let mut advice = Vec::new();

    match levels.iter().filter(|level| **level == 1).count() {
        0 => advice.push(
            "The page has no <h1>. Give it one, its main heading, so that people using screen \
             readers and search engines know what it is."
                .to_string(),
        ),
        1 => {}
        more => advice.push(format!(
            "The page has {more} <h1> headings. Give it one, and make the others <h2>."
        )),
    }

    for pair in levels.windows(2) {
        if pair[1] > pair[0] + 1 {
            advice.push(format!(
                "An <h{}> follows an <h{}>, skipping a level. Headings should step down one \
                 level at a time, so the page's outline makes sense to screen readers.",
                pair[1], pair[0]
            ));
            break;
        }
    }

    advice
}

/// `html`, a page's body that passed [`check`], cleaned by the same list of
/// what a page may hold.
pub fn clean(html: &str) -> String {
    let mut tags: std::collections::HashSet<&str> = HTML_ELEMENTS.iter().copied().collect();
    tags.extend(SVG_ELEMENTS);

    let mut tag_attributes: std::collections::HashMap<&str, std::collections::HashSet<&str>> =
        ELEMENT_ATTRIBUTES
            .iter()
            .map(|(element, attributes)| (*element, attributes.iter().copied().collect()))
            .collect();
    for element in SVG_ELEMENTS {
        tag_attributes.insert(element, SVG_ATTRIBUTES.iter().copied().collect());
    }

    let mut widget_attributes: std::collections::HashSet<&str> = std::collections::HashSet::new();
    widget_attributes.insert("name");
    for widget in widget::all() {
        widget_attributes.extend(widget.params().iter().map(|param| param.name));
    }
    tag_attributes.insert(WIDGET_ELEMENT, widget_attributes);

    ammonia::Builder::default()
        .tags(tags)
        .clean_content_tags(["script", "style"].into_iter().collect())
        .generic_attributes(GENERIC_ATTRIBUTES.iter().copied().collect())
        .generic_attribute_prefixes(ATTRIBUTE_PREFIXES.iter().copied().collect())
        .tag_attributes(tag_attributes)
        .url_schemes(["http", "https", "mailto", "tel"].into_iter().collect())
        .url_relative(ammonia::UrlRelative::PassThrough)
        .link_rel(None)
        .strip_comments(true)
        .clean(html)
        .to_string()
}

#[cfg(test)]
mod tests;
