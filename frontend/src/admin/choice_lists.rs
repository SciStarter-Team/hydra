//! Admin management of the choice lists (see [`crate::choice`]): adding,
//! renaming, reordering, deprecating and deleting their values, and setting
//! what a list asks of each besides its name: where an age band starts, and
//! which kind of audience an audience group is and whether it's "Other"
//! ([`crate::audience`]).
//!
//! Every change answers with the panel re-rendered, which replaces the one on
//! the page, so the list shown is always the list as it now stands.

use std::sync::Arc;

use crate::audience::AudienceKind;
use crate::choice::{ChoiceList, ChoiceValue, order::Order};
use crate::component::{AdminLayout, Component};
use crate::middleware::authorization::Authenticated;
use crate::peering::LoadStorePeered;
use common::{message::user::BasicInfo, timestring::TimeString};
use poem::{
    Endpoint, Route, get, handler, post,
    web::{Form, Path, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;

// ==================== Templates ====================

/// One value, with how many projects and events pick it.
struct ValueRow {
    value: ChoiceValue,
    uses: i64,
}

#[derive(TemplateOnce)]
#[template(path = "admin/choice_lists.stpl.html")]
struct ChoiceListPanel {
    list: ChoiceList,
    rows: Vec<ValueRow>,

    /// What the new-value form holds: empty, or the name just refused.
    name: String,

    /// Why the change asked for was not made.
    refusal: Option<String>,
}

impl ChoiceListPanel {
    async fn load(
        list: ChoiceList,
        name: String,
        refusal: Option<String>,
    ) -> Result<Self, anyhow::Error> {
        let usage = ChoiceValue::usage(list).await?;
        let rows = ChoiceValue::all(list)
            .await?
            .into_iter()
            .map(|value| ValueRow {
                uses: usage.get(&value.slug).copied().unwrap_or(0),
                value,
            })
            .collect();

        Ok(ChoiceListPanel {
            list,
            rows,
            name,
            refusal,
        })
    }

    async fn respond(
        list: ChoiceList,
        name: String,
        refusal: Option<String>,
    ) -> Result<poem::Response, anyhow::Error> {
        Ok(poem::Response::builder()
            .content_type("text/html")
            .body(Self::load(list, name, refusal).await?.render_once()?))
    }

    /// The panel as the list now stands, with nothing refused.
    async fn current(list: ChoiceList) -> Result<poem::Response, anyhow::Error> {
        Self::respond(list, String::new(), None).await
    }

    /// What picks a value: projects, events, or both.
    fn pickers(&self) -> &'static str {
        match self.list {
            ChoiceList::EventFormat | ChoiceList::EventProgram | ChoiceList::EventVenue => "events",
            ChoiceList::Activity => "projects",
            ChoiceList::Topic | ChoiceList::Audience | ChoiceList::AudienceGroup => {
                "projects and events"
            }
        }
    }

    /// What picks a value, for just one.
    fn picker(&self) -> &'static str {
        match self.list {
            ChoiceList::EventFormat | ChoiceList::EventProgram | ChoiceList::EventVenue => "event",
            ChoiceList::Activity => "project",
            ChoiceList::Topic | ChoiceList::Audience | ChoiceList::AudienceGroup => {
                "project or event"
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct ValueForm {
    #[serde(default)]
    name: String,
    /// The age an Audience value's band starts at, blank for a value that
    /// isn't a band.
    #[serde(default)]
    age_from: String,
    /// The kind of audience an audience group is ([`AudienceKind::key`]).
    #[serde(default)]
    audience_kind: String,
    /// Sent when an audience group stands for one the list lacks.
    #[serde(default)]
    other: Option<String>,
}

impl ValueForm {
    /// The name submitted, trimmed.
    fn name(&self) -> String {
        self.name.trim().to_string()
    }

    /// What a value of `list` says besides its name, as submitted; or why it
    /// can't. Only what `list` asks is read.
    fn traits(&self, list: ChoiceList) -> Result<ValueTraits, String> {
        match list {
            ChoiceList::Audience => {
                let age = self.age_from.trim();
                let age_from = match age {
                    "" => None,
                    age => Some(
                        age.parse::<i64>()
                            .ok()
                            .filter(|age| (0..=MOST_YEARS).contains(age))
                            .ok_or_else(|| {
                                "A starting age is a whole number of years.".to_string()
                            })?,
                    ),
                };
                Ok(ValueTraits {
                    age_from,
                    ..ValueTraits::default()
                })
            }
            ChoiceList::AudienceGroup => Ok(ValueTraits {
                audience_kind: Some(
                    AudienceKind::from_key(&self.audience_kind)
                        .ok_or_else(|| "Choose which kind of audience it is.".to_string())?,
                ),
                other: self.other.is_some(),
                ..ValueTraits::default()
            }),
            ChoiceList::EventFormat
            | ChoiceList::EventProgram
            | ChoiceList::EventVenue
            | ChoiceList::Topic
            | ChoiceList::Activity => Ok(ValueTraits::default()),
        }
    }
}

/// The oldest a starting age may be.
const MOST_YEARS: i64 = 120;

/// What a value says besides its name, which only some lists ask
/// ([`ValueForm::traits`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ValueTraits {
    age_from: Option<i64>,
    audience_kind: Option<AudienceKind>,
    other: bool,
}

impl ValueTraits {
    /// What `value` says.
    fn of(value: &ChoiceValue) -> ValueTraits {
        ValueTraits {
            age_from: value.age_from,
            audience_kind: value.audience_kind,
            other: value.other,
        }
    }

    /// Have `value` say this.
    fn set(self, value: &mut ChoiceValue) {
        value.age_from = self.age_from;
        value.audience_kind = self.audience_kind;
        value.other = self.other;
    }
}

/// Which way a value moves in the list.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Direction {
    Up,
    Down,
}

/// The list named by its segment of the path.
fn list_at(path: &str) -> poem::Result<ChoiceList> {
    ChoiceList::from_path(path)
        .ok_or_else(|| poem::Error::from_status(poem::http::StatusCode::NOT_FOUND))
}

// ==================== Validation ====================

/// Why `name` cannot be the name of the list's value `slug` (or of a new
/// value, when `slug` is `None`), or `None` when it can.
async fn refuse_name(
    list: ChoiceList,
    name: &str,
    slug: Option<&str>,
) -> Result<Option<String>, anyhow::Error> {
    if crate::slug::slugify(name).is_empty() {
        return Ok(Some(
            "A name needs at least one letter or digit.".to_string(),
        ));
    }

    if let Some(existing) = ChoiceValue::named(list, name).await?
        && Some(existing.slug.as_str()) != slug
    {
        return Ok(Some(format!(
            "\u{201c}{}\u{201d} is already in the list.",
            existing.name
        )));
    }

    Ok(None)
}

async fn log(
    user_info: &Option<Arc<BasicInfo>>,
    action: &str,
    extra: String,
) -> Result<(), anyhow::Error> {
    if let Some(user_info) = user_info {
        common::service::log_activity(None, action, user_info.user_id, None, extra).await?;
    }
    Ok(())
}

// ==================== Handlers ====================

#[handler]
fn first_list() -> Redirect {
    Redirect::see_other(format!(
        "/-admin/choice-lists/{}",
        ChoiceList::ALL[0].path()
    ))
}

#[handler]
async fn show(
    Path(list): Path<String>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let list = list_at(&list)?;
    let panel = ChoiceListPanel::load(list, String::new(), None).await?;

    let prepared = AdminLayout::new(list.label(), panel)
        .with_sidebar_active("choice-lists")
        .with_breadcrumb("Choice Lists", Some("/-admin/choice-lists"))
        .with_breadcrumb(list.label(), None)
        .prepare(user_info)
        .await?;

    Ok(poem::Response::builder()
        .content_type("text/html")
        .body(prepared.render_once().map_err(anyhow::Error::from)?))
}

#[handler]
async fn create(
    Path(list): Path<String>,
    Form(form): Form<ValueForm>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let list = list_at(&list)?;

    let name = form.name();

    if let Some(refusal) = refuse_name(list, &name, None).await? {
        return Ok(ChoiceListPanel::respond(list, name, Some(refusal)).await?);
    }
    let traits = match form.traits(list) {
        Ok(traits) => traits,
        Err(refusal) => return Ok(ChoiceListPanel::respond(list, name, Some(refusal)).await?),
    };

    let slug = crate::slug::slugify(&name);

    if let Some(existing) = ChoiceValue::with_slug(list, &slug).await? {
        let refusal = format!(
            "\u{201c}{name}\u{201d} is too like \u{201c}{}\u{201d}, which is already in the list.",
            existing.name
        );
        return Ok(ChoiceListPanel::respond(list, name, Some(refusal)).await?);
    }

    let mut value = ChoiceValue {
        list,
        slug: slug.clone(),
        name: name.clone(),
        position: ChoiceValue::next_position(list).await?,
        orrery_id: None,
        deprecated: None,
        age_from: None,
        audience_kind: None,
        other: false,
    };
    traits.set(&mut value);
    value.store().await?;

    log(
        &user_info,
        "choice-value-create",
        format!("{list:?} {slug} {name}"),
    )
    .await?;

    Ok(ChoiceListPanel::current(list).await?)
}

#[handler]
async fn edit(
    Path((list, slug)): Path<(String, String)>,
    Form(form): Form<ValueForm>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let list = list_at(&list)?;

    let name = form.name();

    if let Some(refusal) = refuse_name(list, &name, Some(&slug)).await? {
        return Ok(ChoiceListPanel::respond(list, String::new(), Some(refusal)).await?);
    }
    let traits = match form.traits(list) {
        Ok(traits) => traits,
        Err(refusal) => {
            return Ok(ChoiceListPanel::respond(list, String::new(), Some(refusal)).await?);
        }
    };

    let mut value = ChoiceValue::load((list, slug.clone())).await?;
    let was_traits = ValueTraits::of(&value);
    if value.name != name || was_traits != traits {
        let was = std::mem::replace(&mut value.name, name);
        traits.set(&mut value);
        value.store().await?;
        log(
            &user_info,
            "choice-value-edit",
            format!(
                "{list:?} {slug} {was} {was_traits:?} -> {} {traits:?}",
                value.name
            ),
        )
        .await?;
    }

    Ok(ChoiceListPanel::current(list).await?)
}

#[handler]
async fn move_value(
    Path((list, slug, direction)): Path<(String, String, Direction)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let list = list_at(&list)?;
    // A list offered by name has no order to set.
    if list.order() == Order::ByName {
        return Ok(ChoiceListPanel::current(list).await?);
    }
    let mut values = ChoiceValue::all(list).await?;

    if let Some(index) = values.iter().position(|value| value.slug == slug) {
        let other = match direction {
            Direction::Up => index.checked_sub(1),
            Direction::Down => Some(index + 1).filter(|other| *other < values.len()),
        };

        if let Some(other) = other {
            values.swap(index, other);

            // Numbered afresh from the order shown, so ties left by earlier
            // edits are settled and the swap is all that changes.
            for (position, value) in values.iter_mut().enumerate() {
                let position = position as i64;
                if value.position != position {
                    value.position = position;
                    value.store().await?;
                }
            }

            log(
                &user_info,
                "choice-value-move",
                format!("{list:?} {slug} {direction:?}"),
            )
            .await?;
        }
    }

    Ok(ChoiceListPanel::current(list).await?)
}

/// Deprecate the value, when `deprecated`, so that forms offer it only to
/// what is already saved with it, or offer it again.
async fn set_deprecated(
    list: &str,
    slug: String,
    deprecated: bool,
    user_info: &Option<Arc<BasicInfo>>,
) -> poem::Result<poem::Response> {
    let list = list_at(list)?;

    let mut value = ChoiceValue::load((list, slug.clone())).await?;
    if value.deprecated.is_some() != deprecated {
        value.deprecated = deprecated.then(TimeString::now);
        value.store().await?;
        log(
            user_info,
            if deprecated {
                "choice-value-deprecate"
            } else {
                "choice-value-restore"
            },
            format!("{list:?} {slug}"),
        )
        .await?;
    }

    Ok(ChoiceListPanel::current(list).await?)
}

#[handler]
async fn deprecate(
    Path((list, slug)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    set_deprecated(&list, slug, true, &user_info).await
}

#[handler]
async fn restore(
    Path((list, slug)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    set_deprecated(&list, slug, false, &user_info).await
}

#[handler]
async fn delete(
    Path((list, slug)): Path<(String, String)>,
    Authenticated(user_info): Authenticated,
) -> poem::Result<poem::Response> {
    let list = list_at(&list)?;

    ChoiceValue::delete((list, slug.clone())).await?;

    log(
        &user_info,
        "choice-value-delete",
        format!("{list:?} {slug}"),
    )
    .await?;

    Ok(ChoiceListPanel::current(list).await?)
}

// ==================== Routes ====================

pub fn routes() -> impl Endpoint {
    Route::new()
        .at("/", get(first_list))
        .at("/:list", get(show).post(create))
        .at("/:list/:slug", poem::put(edit).delete(delete))
        .at("/:list/:slug/move/:direction", post(move_value))
        .at(
            "/:list/:slug/deprecated",
            poem::put(deprecate).delete(restore),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    /// The move route names its direction in the path.
    #[tokio::test]
    async fn a_direction_is_read_from_the_path() {
        #[handler]
        fn echo(Path((list, slug, direction)): Path<(String, String, Direction)>) -> String {
            format!("{list} {slug} {direction:?}")
        }

        let client = poem::test::TestClient::new(
            Route::new().at("/:list/:slug/move/:direction", post(echo)),
        );

        client
            .post("/event-formats/bioblitz/move/up")
            .send()
            .await
            .assert_text("event-formats bioblitz Up")
            .await;
        client
            .post("/event-formats/bioblitz/move/down")
            .send()
            .await
            .assert_text("event-formats bioblitz Down")
            .await;
        client
            .post("/event-formats/bioblitz/move/sideways")
            .send()
            .await
            .assert_status(poem::http::StatusCode::BAD_REQUEST);
    }

    fn form(age_from: &str, audience_kind: &str, other: bool) -> ValueForm {
        ValueForm {
            name: "Anything".into(),
            age_from: age_from.into(),
            audience_kind: audience_kind.into(),
            other: other.then(|| "on".into()),
        }
    }

    /// Each list reads only what it asks of a value besides its name.
    #[test]
    fn a_value_says_what_its_list_asks() {
        check!(
            form("35", "", false).traits(ChoiceList::Audience)
                == Ok(ValueTraits {
                    age_from: Some(35),
                    ..ValueTraits::default()
                })
        );
        check!(
            form(" ", "partner", true).traits(ChoiceList::Audience) == Ok(ValueTraits::default())
        );
        check!(
            form("thirty", "", false)
                .traits(ChoiceList::Audience)
                .is_err()
        );
        check!(form("-1", "", false).traits(ChoiceList::Audience).is_err());

        check!(
            form("35", "partner", true).traits(ChoiceList::AudienceGroup)
                == Ok(ValueTraits {
                    audience_kind: Some(AudienceKind::Partner),
                    other: true,
                    ..ValueTraits::default()
                })
        );
        check!(
            form("", "", false).traits(ChoiceList::AudienceGroup)
                == Err("Choose which kind of audience it is.".to_string())
        );

        check!(form("35", "partner", true).traits(ChoiceList::Topic) == Ok(ValueTraits::default()));
    }

    #[test]
    fn every_list_is_found_at_its_path() {
        for list in ChoiceList::ALL {
            check!(list_at(list.path()).ok() == Some(*list));
        }
        check!(list_at("sponsors").is_err());
    }

    #[test]
    fn a_name_is_read_trimmed() {
        let form = ValueForm {
            name: "  Star party ".to_string(),
            age_from: String::new(),
            audience_kind: String::new(),
            other: None,
        };
        check!(form.name() == "Star party");
    }

    fn row(slug: &str, name: &str, position: i64, uses: i64) -> ValueRow {
        ValueRow {
            value: ChoiceValue {
                position,
                ..ChoiceValue::sample(ChoiceList::EventFormat, slug, name, None)
            },
            uses,
        }
    }

    #[test]
    fn a_deprecated_value_says_so_and_can_be_offered_again() {
        let mut webinar = row("webinar", "Webinar", 1, 4);
        webinar.value.deprecated = Some(
            "2026-11-23T12:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .into(),
        );
        let html = ChoiceListPanel {
            list: ChoiceList::EventFormat,
            rows: vec![row("bioblitz", "BioBlitz", 0, 3), webinar],
            name: String::new(),
            refusal: None,
        }
        .render_once()
        .unwrap();

        check!(html.contains(r#"hx-put="/-admin/choice-lists/event-formats/bioblitz/deprecated""#));
        check!(
            !html.contains(r#"hx-delete="/-admin/choice-lists/event-formats/bioblitz/deprecated""#)
        );
        check!(
            html.contains(r#"hx-delete="/-admin/choice-lists/event-formats/webinar/deprecated""#)
        );
        check!(!html.contains(r#"hx-put="/-admin/choice-lists/event-formats/webinar/deprecated""#));
        check!(html.matches("Deprecated").count() == 1);
    }

    #[test]
    fn the_ends_of_the_list_cannot_move_past_them() {
        // The audience groups keep the order they're stored in.
        let group = |slug: &str, name: &str, position: i64| ValueRow {
            value: ChoiceValue {
                position,
                ..ChoiceValue::sample(ChoiceList::AudienceGroup, slug, name, None)
            },
            uses: 0,
        };
        let html = ChoiceListPanel {
            list: ChoiceList::AudienceGroup,
            rows: vec![group("teachers", "Teachers", 0), group("other", "Other", 1)],
            name: String::new(),
            refusal: None,
        }
        .render_once()
        .unwrap();

        let base = "/-admin/choice-lists/audience-groups";
        check!(html.contains(&format!(r#"hx-post="{base}/teachers/move/down""#)));
        check!(!html.contains(&format!(r#"hx-post="{base}/teachers/move/up""#)));
        check!(html.contains(&format!(r#"hx-post="{base}/other/move/up""#)));
        check!(!html.contains(&format!(r#"hx-post="{base}/other/move/down""#)));
        check!(html.contains(&format!(r#"hx-delete="{base}/teachers""#)));
        check!(!html.contains(r#"role="alert""#));
        check!(html.contains("Added at the end of the list."));
    }

    #[test]
    fn a_list_offered_by_name_has_no_order_to_set() {
        let html = ChoiceListPanel {
            list: ChoiceList::EventFormat,
            rows: vec![
                row("bioblitz", "BioBlitz", 0, 3),
                row("other", "Other", 1, 0),
            ],
            name: String::new(),
            refusal: None,
        }
        .render_once()
        .unwrap();

        check!(!html.contains("/move/"));
        check!(html.contains("offer this list by name"));
        check!(html.contains("Placed by its name."));
        check!(html.contains(r#"hx-delete="/-admin/choice-lists/event-formats/bioblitz""#));
    }

    #[test]
    fn an_event_type_list_says_orrery_moves_values_between_them() {
        let html = |list| {
            ChoiceListPanel {
                list,
                rows: vec![],
                name: String::new(),
                refusal: None,
            }
            .render_once()
            .unwrap()
        };

        check!(html(ChoiceList::EventVenue).contains("moves here too"));
        check!(!html(ChoiceList::Topic).contains("moves here too"));
    }

    #[test]
    fn a_refused_name_stays_in_the_box_beside_the_reason() {
        let html = ChoiceListPanel {
            list: ChoiceList::EventFormat,
            rows: vec![],
            name: "<Webinar>".to_string(),
            refusal: Some("\u{201c}<Webinar>\u{201d} is already in the list.".to_string()),
        }
        .render_once()
        .unwrap();

        check!(html.contains(r#"value="&lt;Webinar&gt;""#));
        check!(html.contains(r#"role="alert""#));
        check!(!html.contains("<Webinar>"));
    }
}
