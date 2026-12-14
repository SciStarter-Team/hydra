//! Widgets: parts of a hand-written page that are drawn from the site's data
//! every time the page is shown, written in Rust.
//!
//! A page whose HTML is written by an editor's assistant (an
//! [`crate::editor`] page) places one as an element,
//!
//! ```html
//! <ss-widget name="webinar_list" groups="Audience: Educators, For the Public"></ss-widget>
//! ```
//!
//! and the element is replaced with the widget's output each time the page is
//! served, so the page never shows data frozen on the day it was written.
//! Each attribute other than `name` is one of the widget's parameters, given
//! to it as written; interpreting them is the widget's job.
//!
//! A widget does its work — fetching, filtering, formatting — against a
//! Sailfish template the compiler checks. The alternative, giving page markup
//! data access and expressions of its own, grows a language every time a page
//! needs something new, with the markup in an untyped string in a database row
//! where nothing checks it.

use std::sync::Arc;

use anyhow::Error;
use common::message::user::BasicInfo;
use futures::future::BoxFuture;

/// Where a page holding a widget was requested from, and by whom.
///
/// A widget that filters keeps its state in the URL: that is what lets its
/// filter form be an ordinary GET that works with no JavaScript, with HTMX
/// only upgrading the round trip. It needs `path` to point that form back at
/// the page it lives on, since it cannot know its own address.
#[derive(Clone, Debug, Default)]
pub struct WidgetRequest {
    pub path: String,
    pub query: String,
    pub user: Option<Arc<BasicInfo>>,
}

/// A widget's parameters, as its element's attributes carry them.
pub struct WidgetParams<'a>(&'a [(String, String)]);

impl<'a> WidgetParams<'a> {
    pub fn new(params: &'a [(String, String)]) -> Self {
        WidgetParams(params)
    }

    pub fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    pub fn get_or_empty(&self, key: &str) -> &'a str {
        self.get(key).unwrap_or("")
    }

    /// The names of the parameters given.
    pub fn names(&self) -> impl Iterator<Item = &'a str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }
}

/// One parameter a widget takes, as an assistant is told of it.
#[derive(Debug, Clone, Copy)]
pub struct WidgetParam {
    pub name: &'static str,
    pub required: bool,
    /// What it means and how it is written.
    pub description: &'static str,
}

/// A part of a page drawn from the site's data each time the page is shown.
pub trait Widget: Send + Sync + 'static {
    /// The name its element gives as `name`. Must be unique.
    fn name(&self) -> &'static str;

    /// What it is called when offered to someone choosing one.
    fn label(&self) -> &'static str;

    /// What it shows, for an assistant deciding whether to use it.
    fn description(&self) -> &'static str;

    /// The parameters it takes.
    fn params(&self) -> &'static [WidgetParam];

    /// Refuse `params` if they are not ones it can be shown with, saying
    /// why. Called when a page holding it is saved, so that a mistake is
    /// caught by whoever made it rather than by a visitor. The default
    /// refuses a parameter it does not take, and the lack of one it needs.
    fn check(&self, params: WidgetParams<'_>) -> Result<(), String> {
        for name in params.names() {
            if !self.params().iter().any(|param| param.name == name) {
                return Err(format!(
                    "the {} widget takes no parameter called {name}",
                    self.name()
                ));
            }
        }

        for param in self.params().iter().filter(|param| param.required) {
            if params
                .get(param.name)
                .is_none_or(|value| value.trim().is_empty())
            {
                return Err(format!(
                    "the {} widget needs its {} parameter",
                    self.name(),
                    param.name
                ));
            }
        }

        Ok(())
    }

    /// Render it for `request`, as the HTML to put in its element's place.
    fn render<'a>(
        &'a self,
        request: &'a WidgetRequest,
        params: WidgetParams<'a>,
    ) -> BoxFuture<'a, Result<String, Error>>;
}

/// One widget's entry in the registry.
///
/// Registration is by [`inventory`], so a widget is declared where it is
/// defined and there is no central list to fall out of date.
pub struct WidgetRegistration {
    pub widget: &'static dyn Widget,
}

inventory::collect!(WidgetRegistration);

/// The widget called `name`.
pub fn lookup(name: &str) -> Option<&'static dyn Widget> {
    inventory::iter::<WidgetRegistration>()
        .find(|registration| registration.widget.name() == name)
        .map(|registration| registration.widget)
}

/// Every registered widget, for offering.
pub fn all() -> Vec<&'static dyn Widget> {
    inventory::iter::<WidgetRegistration>()
        .map(|registration| registration.widget)
        .collect()
}

/// Registers a widget so [`lookup`] can find it.
///
/// ```ignore
/// pub struct WebinarList;
/// impl Widget for WebinarList { /* ... */ }
/// register_widget!(WebinarList);
/// ```
#[macro_export]
macro_rules! register_widget {
    ($widget:expr) => {
        inventory::submit! {
            $crate::widget::WidgetRegistration { widget: &$widget }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_widget_names_are_unique() {
        let mut names: Vec<&str> = all().iter().map(|widget| widget.name()).collect();
        let count = names.len();

        names.sort_unstable();
        names.dedup();

        assert_eq!(
            names.len(),
            count,
            "two widgets registered under the same name; `lookup` would silently pick one"
        );
    }

    #[test]
    fn every_registered_widget_is_reachable_by_name() {
        for widget in all() {
            assert!(
                lookup(widget.name()).is_some(),
                "{} registered but not found by lookup",
                widget.name()
            );
        }
    }

    #[test]
    fn an_unregistered_name_finds_nothing() {
        assert!(lookup("no_such_widget_exists").is_none());
    }

    /// Every widget's parameters are documented, since an assistant has
    /// nothing else to go on.
    #[test]
    fn every_widget_describes_itself_and_its_parameters() {
        for widget in all() {
            assert!(!widget.description().is_empty(), "{}", widget.name());
            for param in widget.params() {
                assert!(
                    !param.description.is_empty(),
                    "{}'s {} parameter",
                    widget.name(),
                    param.name
                );
            }
        }
    }
}
