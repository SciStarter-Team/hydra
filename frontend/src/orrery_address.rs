//! Orrery's addresses for the pages it built anew in Rust (an event's or a
//! project's page and what belongs to it, the add forms, the finders), so
//! that a link or a bookmark made before the cutover still arrives: hydra
//! answers one by sending the request on to its own address for the same
//! thing, where the two differ. The catch-all route asks here about any
//! address that names nothing of hydra's own (`main.rs`'s `entity_page`).
//!
//! Orrery serves the pages it hasn't yet made live under [`SANDBOX`], and
//! the rest at the top level, an event's and a project's at `/<slug>`.

use crate::{
    component::detail_page::markdown,
    entity::{Entity, EntityKind},
    event,
    peering::LoadStorePeered,
    project,
};

/// Where orrery serves pages while they're reviewed. An address under it
/// names what the same address without it does.
const SANDBOX: &str = "/sandbox";

/// Orrery's add forms and hydra's addresses for them. What's under one
/// (`/check`, `/draft`) is under the other alike.
const ADD_FORMS: [(&str, &str); 2] = [
    ("/add-event", event::form::ADD_PATH),
    ("/add-project", project::form::ADD_PATH),
];

/// Hydra's address for what orrery serves at `path`, when it's one of
/// these pages and hydra's address differs; `None` otherwise.
pub async fn hydra_path(path: &str) -> Option<String> {
    match unsandboxed(path) {
        Some(path) => Some(unsandboxed_hydra_path(&path).await.unwrap_or(path)),
        None => unsandboxed_hydra_path(path).await,
    }
}

/// [`hydra_path`] for an address outside the sandbox.
async fn unsandboxed_hydra_path(path: &str) -> Option<String> {
    match add_form(path) {
        Some(path) => Some(path),
        None => page(path).await,
    }
}

/// `path` without the sandbox's prefix, when it has it.
fn unsandboxed(path: &str) -> Option<String> {
    let rest = path.strip_prefix(SANDBOX)?;
    if rest.is_empty() {
        Some("/".to_string())
    } else if rest.starts_with('/') {
        Some(rest.to_string())
    } else {
        None
    }
}

/// Hydra's address for `path`, when it's one of orrery's add forms or
/// something under one.
fn add_form(path: &str) -> Option<String> {
    ADD_FORMS.iter().find_map(|(orrery, hydra)| {
        let rest = path.strip_prefix(orrery)?;
        (rest.is_empty() || rest.starts_with('/')).then(|| format!("{hydra}{rest}"))
    })
}

/// Hydra's address for `path`, when it's an event's or a project's page at
/// orrery's `/<slug>`, its Markdown at `/<slug>.md`, or something of the
/// page's under it.
async fn page(path: &str) -> Option<String> {
    let path = path.strip_prefix('/')?;
    let (slug, rest) = match path.split_once('/') {
        Some((slug, rest)) => (slug, Some(rest)),
        None => (path, None),
    };
    let (slug, suffix) = match (rest, slug.strip_suffix(markdown::SUFFIX)) {
        (None, Some(slug)) => (slug, Some(markdown::SUFFIX.to_string())),
        _ => (slug, None),
    };
    let entity = Entity::load(slug.to_string()).await.ok()?;
    let suffix = match (suffix, rest) {
        (Some(suffix), _) => suffix,
        (None, None) => String::new(),
        (None, Some(rest)) => belonging(entity.kind(), rest)?,
    };
    matches!(entity.kind(), EntityKind::Event | EntityKind::Project)
        .then(|| format!("{}{suffix}", entity.canonical_path()))
}

/// Where hydra has what orrery has at `rest` under the page of an entity of
/// `kind`, as a suffix of the page's own address.
fn belonging(kind: &EntityKind, rest: &str) -> Option<String> {
    let segments: Vec<&str> = rest.split('/').collect();
    let same = || Some(format!("/{rest}"));
    match (kind, segments.as_slice()) {
        (EntityKind::Event | EntityKind::Project, ["edit"] | ["edit", "check"]) => same(),
        (EntityKind::Event, ["calendar", _]) => same(),
        (
            EntityKind::Project,
            ["stats"] | ["recruitment"] | ["tools"] | ["messages"] | ["messages", "sent"],
        ) => same(),
        (EntityKind::Project, ["volunteer"]) => Some("/participants".to_string()),
        (EntityKind::Project, ["volunteer", action @ ("star" | "message")]) => {
            Some(format!("/participants/{action}"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    #[test]
    fn the_sandbox_names_what_the_address_without_it_does() {
        check!(unsandboxed("/sandbox/finder").as_deref() == Some("/finder"));
        check!(unsandboxed("/sandbox/hike/edit").as_deref() == Some("/hike/edit"));
        check!(unsandboxed("/sandbox").as_deref() == Some("/"));
        check!(unsandboxed("/sandbox/").as_deref() == Some("/"));
        check!(unsandboxed("/sandboxes").is_none());
        check!(unsandboxed("/finder").is_none());
    }

    #[test]
    fn the_add_forms_and_what_is_under_them_move_together() {
        check!(add_form("/add-event").as_deref() == Some(event::form::ADD_PATH));
        check!(add_form("/add-event/check").as_deref() == Some("/add/event/check"));
        check!(add_form("/add-project/draft").as_deref() == Some("/add/project/draft"));
        check!(add_form("/add-events").is_none());
        check!(add_form("/add").is_none());
    }

    #[test]
    fn what_belongs_to_a_page_keeps_its_place_or_takes_hydras_name() {
        check!(belonging(&EntityKind::Event, "edit").as_deref() == Some("/edit"));
        check!(belonging(&EntityKind::Project, "edit/check").as_deref() == Some("/edit/check"));
        check!(belonging(&EntityKind::Event, "calendar/2").as_deref() == Some("/calendar/2"));
        check!(
            belonging(&EntityKind::Project, "messages/sent").as_deref() == Some("/messages/sent")
        );
        check!(belonging(&EntityKind::Project, "volunteer").as_deref() == Some("/participants"));
        check!(
            belonging(&EntityKind::Project, "volunteer/star").as_deref()
                == Some("/participants/star")
        );
    }

    #[test]
    fn nothing_else_belongs_to_a_page() {
        check!(belonging(&EntityKind::Project, "calendar/2").is_none());
        check!(belonging(&EntityKind::Event, "stats").is_none());
        check!(belonging(&EntityKind::Project, "volunteer/other").is_none());
        check!(belonging(&EntityKind::DressedHtml, "edit").is_none());
    }
}
