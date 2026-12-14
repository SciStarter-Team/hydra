//! Parts of an editor's page shown only to some visitors: those signed in or
//! not, and those holding a particular badge or not.
//!
//! The page's HTML marks a part with a class, and the page's container is
//! given classes describing who is looking; a rule of the page's stylesheet
//! hides each part its visitor is not meant to see. Every visitor is sent
//! the same HTML, so this suits what makes the page fit its reader, and never
//! anything that must be kept from someone: a hidden part is still in the
//! page.
//!
//! | Class               | Shown to                                  |
//! |---------------------|-------------------------------------------|
//! | `when-signed-in`    | visitors who are signed in                |
//! | `when-signed-out`   | visitors who are not                      |
//! | `when-badge-NAME`   | visitors holding the badge called NAME    |
//! | `unless-badge-NAME` | visitors not holding it (or not signed in)|

use std::collections::BTreeSet;

use common::badge::Badge;

/// A condition a part of a page is shown under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    SignedIn,
    SignedOut,
    HasBadge(Badge),
    LacksBadge(Badge),
}

/// Conditions are ordered as their classes are, so that a page's stylesheet
/// is written the same way every time it is saved.
impl Ord for Condition {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.class().cmp(&other.class())
    }
}

impl PartialOrd for Condition {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A condition is stored and sent as its class.
impl serde::Serialize for Condition {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.class())
    }
}

impl<'de> serde::Deserialize<'de> for Condition {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let class = String::deserialize(deserializer)?;
        Condition::from_class(&class).map_err(serde::de::Error::custom)
    }
}

/// The prefix of every class naming a condition.
const PREFIXES: &[&str] = &["when-", "unless-"];

/// The class every page container carries, so that a rule can say "a
/// visitor without this badge".
pub const VIEWER_CLASS: &str = "ss-viewer";

/// The name a badge is given in condition classes: short, readable, and
/// fixed, since pages are written with it.
pub fn badge_name(badge: Badge) -> &'static str {
    match badge {
        Badge::FoundationsOfCitizenScience => "foundations",
        Badge::LibrariesAsHubsForCitizenScience => "libraries",
        Badge::BuildingDataLiteracyThroughCommunityAndCitizenScience => "data-literacy",
        Badge::TeachingInHigherEducationWithCitizenScience => "higher-education",
        Badge::DataEthicsForPractitioners => "data-ethics",
        Badge::IdealParticipatoryScience => "ideal-participatory-science",
        Badge::OneMillionActsOfScience2024 => "acts-of-science-2024",
        Badge::SciStarterAmbassador => "ambassador",
        Badge::OneMillionActsOfScience2025 => "acts-of-science-2025",
        Badge::OneMillionActsOfScience2026 => "acts-of-science-2026",
        Badge::CitizenScienceForK12Educators => "k12-educators",
    }
}

/// The badge called `name` in condition classes.
pub fn badge_named(name: &str) -> Option<Badge> {
    Badge::all()
        .iter()
        .copied()
        .find(|badge| badge_name(*badge) == name)
}

/// Whether `class` is meant as a condition, known or not.
pub fn is_condition_class(class: &str) -> bool {
    PREFIXES.iter().any(|prefix| class.starts_with(prefix))
}

impl Condition {
    /// The condition `class` names; `Err` with what is wrong for a class
    /// meant as one ([`is_condition_class`]) that names none.
    pub fn from_class(class: &str) -> Result<Condition, String> {
        match class {
            "when-signed-in" => return Ok(Condition::SignedIn),
            "when-signed-out" => return Ok(Condition::SignedOut),
            _ => {}
        }

        let (badge, wanted) = if let Some(name) = class.strip_prefix("when-badge-") {
            (name, true)
        } else if let Some(name) = class.strip_prefix("unless-badge-") {
            (name, false)
        } else {
            return Err(format!(
                "{class} is not a condition: use when-signed-in, when-signed-out, \
                 when-badge-NAME or unless-badge-NAME"
            ));
        };

        let badge = badge_named(badge)
            .ok_or_else(|| format!("{class} names no badge; the badges are {}", badge_list()))?;

        Ok(if wanted {
            Condition::HasBadge(badge)
        } else {
            Condition::LacksBadge(badge)
        })
    }

    /// The class that marks a part shown under it.
    pub fn class(&self) -> String {
        match self {
            Condition::SignedIn => "when-signed-in".to_string(),
            Condition::SignedOut => "when-signed-out".to_string(),
            Condition::HasBadge(badge) => format!("when-badge-{}", badge_name(*badge)),
            Condition::LacksBadge(badge) => format!("unless-badge-{}", badge_name(*badge)),
        }
    }

    /// The badge it depends on, if any.
    pub fn badge(&self) -> Option<Badge> {
        match self {
            Condition::HasBadge(badge) | Condition::LacksBadge(badge) => Some(*badge),
            Condition::SignedIn | Condition::SignedOut => None,
        }
    }

    /// Whether a part marked with it is shown to `viewer`.
    pub fn shows_to(&self, viewer: &Viewer) -> bool {
        match self {
            Condition::SignedIn => viewer.signed_in,
            Condition::SignedOut => !viewer.signed_in,
            Condition::HasBadge(badge) => viewer.badges.contains(badge),
            Condition::LacksBadge(badge) => !viewer.badges.contains(badge),
        }
    }

    /// The rule hiding a part marked with it from those it is not for.
    fn rule(&self) -> String {
        let hidden_from = match self {
            Condition::SignedIn => ".ss-viewer-signed-out".to_string(),
            Condition::SignedOut => ".ss-viewer-signed-in".to_string(),
            Condition::HasBadge(badge) => {
                format!(".{VIEWER_CLASS}:not(.{})", holds_class(*badge))
            }
            Condition::LacksBadge(badge) => format!(".{}", holds_class(*badge)),
        };

        format!("{hidden_from} .{} {{ display: none; }}", self.class())
    }
}

/// The class a page container carries when its visitor holds `badge`.
fn holds_class(badge: Badge) -> String {
    format!("ss-viewer-has-{}", badge_name(badge))
}

/// Every badge's condition name, for telling someone what they may write.
pub fn badge_list() -> String {
    Badge::all()
        .iter()
        .map(|badge| badge_name(*badge))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The stylesheet hiding the parts of a page marked with `conditions`. It
/// is in a layer of its own after the page's own rules, so that nothing a
/// page does to a part's display can show it to the wrong visitor.
pub fn stylesheet(conditions: &BTreeSet<Condition>) -> String {
    if conditions.is_empty() {
        return String::new();
    }

    let rules: Vec<String> = conditions.iter().map(Condition::rule).collect();
    format!("@layer conditions {{\n  {}\n}}\n", rules.join("\n  "))
}

/// `html` with the parts not shown to `viewer` taken out: the page as they
/// see it, for a reader that does not apply its stylesheet, such as the
/// page's Markdown.
pub fn shown_to(html: &str, viewer: &Viewer) -> Result<String, lol_html::errors::RewritingError> {
    lol_html::rewrite_str(
        html,
        lol_html::RewriteStrSettings::new().append_element_content_handler(lol_html::element!(
            "[class]",
            |element| {
                let hidden = element
                    .get_attribute("class")
                    .unwrap_or_default()
                    .split_whitespace()
                    .filter_map(|class| Condition::from_class(class).ok())
                    .any(|condition| !condition.shows_to(viewer));
                if hidden {
                    element.remove();
                }
                Ok(())
            }
        )),
    )
}

/// Who is looking at a page, as far as its conditions care.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Viewer {
    pub signed_in: bool,
    /// The badges they hold, of those the page's conditions name.
    pub badges: Vec<Badge>,
}

impl Viewer {
    /// The classes of the page container for this visitor.
    pub fn classes(&self) -> String {
        let mut classes = vec![
            VIEWER_CLASS.to_string(),
            if self.signed_in {
                "ss-viewer-signed-in".to_string()
            } else {
                "ss-viewer-signed-out".to_string()
            },
        ];
        classes.extend(self.badges.iter().map(|badge| holds_class(*badge)));

        classes.join(" ")
    }

    /// The visitor an editor previews a page as: `signed-out`, `signed-in`,
    /// or `badge:NAME` (signed in, holding that badge).
    pub fn previewed_as(spec: &str) -> Option<Viewer> {
        match spec {
            "signed-out" => Some(Viewer::default()),
            "signed-in" => Some(Viewer {
                signed_in: true,
                badges: Vec::new(),
            }),
            _ => {
                let badge = badge_named(spec.strip_prefix("badge:")?)?;
                Some(Viewer {
                    signed_in: true,
                    badges: vec![badge],
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn every_badge_has_its_own_name() {
        let names: BTreeSet<&str> = Badge::all().iter().map(|b| badge_name(*b)).collect();

        check!(names.len() == Badge::all().len());
        for badge in Badge::all() {
            check!(badge_named(badge_name(*badge)) == Some(*badge));
        }
    }

    #[test]
    fn condition_classes_round_trip() {
        for condition in [
            Condition::SignedIn,
            Condition::SignedOut,
            Condition::HasBadge(Badge::SciStarterAmbassador),
            Condition::LacksBadge(Badge::FoundationsOfCitizenScience),
        ] {
            check!(Condition::from_class(&condition.class()) == Ok(condition));
        }
    }

    #[test]
    fn a_misnamed_condition_says_what_is_wrong() {
        let unknown_badge = Condition::from_class("when-badge-wizard").unwrap_err();
        check!(unknown_badge.contains("ambassador"));

        let unknown_condition = Condition::from_class("when-raining").unwrap_err();
        check!(unknown_condition.contains("when-signed-in"));
    }

    #[test]
    fn the_stylesheet_hides_each_part_from_those_it_is_not_for() {
        let sheet = stylesheet(&BTreeSet::from([
            Condition::SignedIn,
            Condition::HasBadge(Badge::SciStarterAmbassador),
            Condition::LacksBadge(Badge::SciStarterAmbassador),
        ]));

        check!(sheet.starts_with("@layer conditions {"));
        check!(sheet.contains(".ss-viewer-signed-out .when-signed-in { display: none; }"));
        check!(sheet.contains(
            ".ss-viewer:not(.ss-viewer-has-ambassador) .when-badge-ambassador { display: none; }"
        ));
        check!(
            sheet.contains(".ss-viewer-has-ambassador .unless-badge-ambassador { display: none; }")
        );
        check!(stylesheet(&BTreeSet::new()).is_empty());
    }

    #[test]
    fn a_viewer_is_described_by_classes() {
        let viewer = Viewer {
            signed_in: true,
            badges: vec![Badge::SciStarterAmbassador],
        };

        check!(viewer.classes() == "ss-viewer ss-viewer-signed-in ss-viewer-has-ambassador");
        check!(Viewer::default().classes() == "ss-viewer ss-viewer-signed-out");
    }

    #[test]
    fn the_page_as_a_visitor_sees_it_lacks_what_is_hidden_from_them() {
        let html = r#"<p class="when-signed-in">Welcome back</p><p class="mt-4 when-signed-out">Join us</p><p class="unless-badge-ambassador">Become an ambassador</p>"#;

        let anonymous = shown_to(html, &Viewer::default()).unwrap();
        check!(
            anonymous
                == r#"<p class="mt-4 when-signed-out">Join us</p><p class="unless-badge-ambassador">Become an ambassador</p>"#
        );

        let ambassador = Viewer {
            signed_in: true,
            badges: vec![Badge::SciStarterAmbassador],
        };
        check!(
            shown_to(html, &ambassador).unwrap() == r#"<p class="when-signed-in">Welcome back</p>"#
        );
    }

    #[test]
    fn editors_preview_as_any_visitor() {
        check!(Viewer::previewed_as("signed-out") == Some(Viewer::default()));
        check!(
            Viewer::previewed_as("badge:ambassador")
                .unwrap()
                .badges
                .len()
                == 1
        );
        check!(Viewer::previewed_as("badge:wizard").is_none());
        check!(Viewer::previewed_as("upside-down").is_none());
    }
}
