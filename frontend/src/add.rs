pub mod name_match;
pub mod regions;
pub mod related;
pub mod same_name;
pub mod words;

use poem::{
    IntoResponse, Response, handler,
    session::Session,
    web::{Html, Query},
};
use sailfish::TemplateOnce;
use serde::{Deserialize, Serialize};

use common::{message::user::BasicInfo, shared::db};

use crate::{
    component::{
        Component, Head, StandardLayout,
        image_field::{ImageLayout, ImageUploadResult},
    },
    exchange::SubmissionExchange,
    middleware::{authorization::Authenticated, same_origin::SameOrigin},
};

// ---------------------------------------------------------------------------
// Chooser landing page
// ---------------------------------------------------------------------------

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_chooser.stpl.html")]
struct AddChooserPage {
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<AddChooserContent> as Component>::Prepared,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_chooser_content.stpl.html")]
struct AddChooserContent {
    logged_in: bool,
}

/// Landing page for the contribute flow: lets a visitor choose whether
/// to add a project or an event. The submission forms themselves live
/// at `/add/project` and `/add/event` and require authentication.
#[handler]
#[tracing::instrument]
pub async fn add_chooser_page(
    Authenticated(user_info): Authenticated,
    session: &Session,
    Query(query): Query<AddQuery>,
) -> Result<Response, anyhow::Error> {
    // The chooser only passes the exchange on to the form picked from it.
    session_exchange(session, &query).await?;

    let layout = StandardLayout::new(
        "/add",
        AddChooserContent {
            logged_in: user_info.is_some(),
        },
    )
    .prepare(user_info.clone())
    .await?;

    AddChooserPage {
        head: Head::default().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

// ---------------------------------------------------------------------------
// Shared add-form components (used by both the event form and the project form)
// ---------------------------------------------------------------------------

/// The tag-pill widget with HTMX autocomplete, backed by `js/tags-input.js`.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/tag_input.stpl.html")]
pub(crate) struct TagInput {
    pub(crate) value: String,
    /// What the tags are for, under the field.
    pub(crate) help: &'static str,
}

// ---------------------------------------------------------------------------
// Shared: the exchange a submission is made through
// ---------------------------------------------------------------------------

/// The query an add page can be opened with.
#[derive(Debug, Default, Deserialize)]
pub struct AddQuery {
    /// The `path_id` of the exchange the submission is made through, which
    /// is how an exchange's "Add a Project" and "Add an Event" links open
    /// these pages. Present but empty, it stops submitting through one.
    exchange: Option<String>,
}

impl AddQuery {
    /// The form at `path` for the same exchange, to come back to after
    /// signing in.
    fn come_back_to(&self, path: &str) -> String {
        match self.exchange.as_deref() {
            Some(exchange) => format!("{path}?exchange={}", urlencoding::encode(exchange)),
            None => path.to_string(),
        }
    }
}

/// The session key holding the `path_id` of the exchange this visitor's
/// submissions go through.
const SESSION_EXCHANGE: &str = "submission_exchange";

/// How long the exchange is remembered once no add page has used it. A
/// session lasts months, and someone who once followed an exchange's link
/// does not mean everything they add afterwards to go to it.
const SESSION_EXCHANGE_IDLE: jiff::SignedDuration = jiff::SignedDuration::from_hours(4);

/// The exchange remembered in the session, and when an add page last used
/// it.
#[derive(Debug, Serialize, Deserialize)]
struct RememberedExchange {
    path_id: String,
    used: jiff::Timestamp,
}

impl RememberedExchange {
    /// Whether it has gone unused long enough at `now` to be forgotten.
    fn lapsed(&self, now: jiff::Timestamp) -> bool {
        now.duration_since(self.used) > SESSION_EXCHANGE_IDLE
    }
}

/// The exchange this visitor's submissions go through.
///
/// An add page opened with `?exchange=` remembers it in the session, so
/// that a project or event started later from the site's own "add" links
/// still goes to that exchange; an empty `?exchange=` clears it. Each add
/// page that uses it keeps it for another [`SESSION_EXCHANGE_IDLE`], and
/// after that long unused it is forgotten, as is one that names no
/// exchange.
pub(crate) async fn session_exchange(
    session: &Session,
    query: &AddQuery,
) -> Result<Option<SubmissionExchange>, anyhow::Error> {
    let now = jiff::Timestamp::now();

    let path_id = match query.exchange.as_deref().map(str::trim) {
        Some("") => None,
        Some(path_id) => Some(path_id.to_string()),
        None => session
            .get::<RememberedExchange>(SESSION_EXCHANGE)
            .filter(|remembered| !remembered.lapsed(now))
            .map(|remembered| remembered.path_id),
    };

    let exchange = match &path_id {
        Some(path_id) => SubmissionExchange::find(path_id).await?,
        None => None,
    };

    match (path_id, &exchange) {
        (Some(path_id), Some(_)) => {
            session.set(SESSION_EXCHANGE, RememberedExchange { path_id, used: now })
        }
        _ => session.remove(SESSION_EXCHANGE),
    }

    Ok(exchange)
}

/// Whether what `user` submits through `exchange` is published as it
/// arrives. Nothing is without an exchange, or before anyone has signed in.
pub(crate) async fn published_on_arrival(
    exchange: Option<&SubmissionExchange>,
    user: Option<&BasicInfo>,
) -> Result<bool, anyhow::Error> {
    match (exchange, user) {
        (Some(exchange), Some(user)) => exchange.publishes_for(user).await,
        _ => Ok(false),
    }
}

/// The notice under an add form's heading naming the exchange the
/// submission goes through, and the form's field carrying it. Answering
/// the notice's link replaces it, and the field out of band, with an empty
/// one.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_exchange_notice.stpl.html")]
pub struct ExchangeNotice<'a> {
    pub exchange: Option<&'a SubmissionExchange>,
    /// Whether the exchange publishes what this visitor adds as it arrives,
    /// as [`SubmissionExchange::publishes_for`] decides.
    pub publishes: bool,
    /// What is being added: "project" or "event".
    pub noun: &'a str,
    /// The form's own path, which the link falls back to without htmx.
    pub path: &'a str,
    /// Whether this is the reply to the link, which also clears the field.
    pub oob: bool,
}

/// An add page's invitation to sign in, for a visitor who isn't, in place
/// of the form: logging in or signing up comes back to the form, for the
/// same exchange.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_sign_in.stpl.html")]
pub struct SignIn {
    /// The form's heading, as it reads signed in.
    title: &'static str,
    /// What is being added, with its article: "a project" or "an event".
    adding: &'static str,
    /// Where to come back to, encoded for a query.
    next: String,
}

impl SignIn {
    /// The invitation for the add form at `path`, as `query` asked for it.
    pub fn new(title: &'static str, adding: &'static str, path: &str, query: &AddQuery) -> Self {
        SignIn {
            title,
            adding,
            next: urlencoding::encode(&query.come_back_to(path)).into_owned(),
        }
    }

    /// The add page at `path` with this invitation in place of its form.
    pub async fn page(self, path: &str) -> Result<Response, anyhow::Error> {
        let title = self.title;
        let layout = StandardLayout::new(path, SignInContent { sign_in: self })
            .prepare(None)
            .await?;
        SignInPage {
            title,
            head: Head::default().prepare(None).await?,
            layout,
        }
        .into_response(None)
        .await
    }
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_sign_in_page.stpl.html")]
struct SignInPage {
    title: &'static str,
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<SignInContent> as Component>::Prepared,
}

/// The invitation where the form would be, in the add form's page.
#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_sign_in_content.stpl.html")]
struct SignInContent {
    sign_in: SignIn,
}

/// The notice, inside an add form, that what was entered before it was left
/// has been brought back (`add_draft` in src/event/form.rs and
/// src/project/form.rs), with the way to start over, which the form's script
/// answers (js/detail-form.js).
#[derive(sailfish::TemplateOnce, Default)]
#[template(path = "site/form_restored.stpl.html")]
pub struct RestoredNotice;

/// POST `/add/exchange/clear` — stop submitting through an exchange, in
/// answer to the link in [`ExchangeNotice`].
#[handler]
pub async fn add_exchange_clear(session: &Session) -> Result<Response, anyhow::Error> {
    session.remove(SESSION_EXCHANGE);

    let html = ExchangeNotice {
        exchange: None,
        publishes: false,
        noun: "",
        path: "",
        oob: true,
    }
    .render_once()?;

    Ok(Html(html).into_response())
}

fn html_fragment(body: String) -> Response {
    Response::builder().content_type("text/html").body(body)
}

// ---------------------------------------------------------------------------
// Shared: tag autocomplete, image upload and place search
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct TagSearchQuery {
    #[serde(default)]
    q: String,
}

#[derive(sailfish::TemplateOnce)]
#[template(path = "site/add_tag_suggestions.stpl.html")]
struct TagSuggestions {
    tags: Vec<String>,
    /// Whether there was a query to answer; an emptied input clears the
    /// status line rather than reporting no matches.
    searched: bool,
}

/// GET `/add/tag-search?q=` — suggest existing tags (across both projects and
/// events) that contain what's typed, at most ten in
/// [`name_match::NameMatch`] order and then by tag, to reduce duplication.
/// Shared by both add forms.
#[handler]
#[tracing::instrument]
pub async fn add_tag_search(
    Query(query): Query<TagSearchQuery>,
) -> Result<Response, anyhow::Error> {
    let q = query.q.trim();
    if q.is_empty() {
        let none = TagSuggestions {
            tags: Vec::new(),
            searched: false,
        };
        return Ok(html_fragment(none.render_once()?));
    }

    let matched = name_match::NameMatch::of(q);
    let mut search = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        "SELECT tag FROM (SELECT tag FROM event_tags UNION SELECT tag FROM project_tags) WHERE ",
    );
    matched.push_matches(&mut search, "tag");
    search.push(" GROUP BY tag ORDER BY ");
    matched.push_order(&mut search, "tag");
    search.push(", tag");
    let tags = search
        .build_query_scalar::<String>()
        .fetch_all(db())
        .await?
        .into_iter()
        // Staff's own tags are never offered, as orrery never offers them.
        .filter(|tag| !crate::tag::is_hidden(tag))
        .take(10)
        .collect();

    Ok(html_fragment(
        TagSuggestions {
            tags,
            searched: true,
        }
        .render_once()?,
    ))
}

/// POST `/add/upload-image` — store an uploaded image (untracked) and return
/// out-of-band updates setting the shared image URL field + preview. Shared by
/// both add forms.
#[handler]
#[tracing::instrument(skip(multipart))]
pub async fn add_upload_image(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    mut multipart: poem::web::Multipart,
) -> Result<Response, anyhow::Error> {
    let user = user_info.ok_or_else(|| anyhow::anyhow!("Authentication required"))?;

    // The upload control sends its field's layout alongside the file (the
    // enclosing form's other values come along too, and are ignored), so the
    // answer can render the URL input the way that layout does.
    let mut layout = ImageLayout::default();
    let mut link = true;
    let mut url = None;

    while let Some(field) = multipart.next_field().await? {
        match field.name() {
            Some("image_layout") => {
                layout = field.text().await?.parse()?;
            }
            Some("image_link") => {
                link = field.text().await? != "false";
            }
            Some("file") if url.is_none() => {
                let stored = crate::upload::store_untracked(
                    field,
                    Some(user.user_id),
                    crate::upload::kind::Wanted::Image,
                )
                .await;
                match stored {
                    Ok(stored) => url = Some(stored),
                    Err(err) => match crate::upload::kind::Refused::of(&err) {
                        // The upload control's status line says why.
                        Some(reason) => {
                            return Ok(html_fragment(format!(
                                r#"<span class="text-alert">{}</span>"#,
                                crate::component::html_escape(reason)
                            )));
                        }
                        None => return Err(err),
                    },
                }
            }
            _ => {}
        }
    }

    let url = url.ok_or_else(|| anyhow::anyhow!("No file provided"))?;
    Ok(html_fragment(
        ImageUploadResult { url, layout, link }.render_once()?,
    ))
}

#[cfg(test)]
mod tests {
    use assert2::check;
    use ulid::Ulid;

    use super::*;
    use crate::{
        choice::{ChoiceList, ChoiceValue},
        component::{floating_field::FormError, location_picker::LocationPicker},
    };

    fn exchange() -> SubmissionExchange {
        SubmissionExchange {
            exchange_id: Ulid::new().to_string(),
            path_id: 42,
            name: "SciStarter Australia".to_string(),
            notice: String::new(),
            restricted_add: false,
        }
    }

    #[test]
    fn the_exchange_notice_names_the_reviewer_and_offers_scistarter_instead() {
        let exchange = exchange();
        let html = ExchangeNotice {
            exchange: Some(&exchange),
            publishes: false,
            noun: "event",
            path: "/add/event",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            "You&rsquo;re adding this event through <strong>SciStarter Australia</strong>, \
             who will be responsible for reviewing it."
        ));
        check!(html.contains(r#"href="/add/event?exchange=" hx-post="/add/exchange/clear""#));
        check!(!html.contains("hx-swap-oob"));
    }

    #[test]
    fn an_exchanges_own_notice_replaces_the_standard_sentence() {
        let exchange = SubmissionExchange {
            notice: "The Australian volunteer will review <your> submission.".to_string(),
            ..exchange()
        };
        let html = ExchangeNotice {
            exchange: Some(&exchange),
            publishes: false,
            noun: "project",
            path: "/add/project",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains("The Australian volunteer will review &lt;your&gt; submission."));
        check!(!html.contains("responsible for reviewing"));
        check!(html.contains(r#"href="/add/project?exchange=" hx-post="/add/exchange/clear""#));
    }

    #[test]
    fn an_exchange_that_publishes_what_its_people_add_says_so() {
        let exchange = SubmissionExchange {
            notice: "The Australian volunteer will review your submission.".to_string(),
            restricted_add: true,
            ..exchange()
        };
        let html = ExchangeNotice {
            exchange: Some(&exchange),
            publishes: true,
            noun: "event",
            path: "/add/event",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            "You&rsquo;re adding this event to <strong>SciStarter Australia</strong>, \
             which will publish it as soon as you submit it."
        ));
        check!(!html.contains("review"));
    }

    #[test]
    fn without_an_exchange_the_notice_is_empty() {
        let html = ExchangeNotice {
            exchange: None,
            publishes: false,
            noun: "project",
            path: "/add/project",
            oob: false,
        }
        .render_once()
        .unwrap();

        check!(html.contains(r#"<div id="submission-exchange">"#));
        check!(!html.contains("adding this"));
        check!(!html.contains("<input"));
    }

    #[test]
    fn choosing_scistarter_also_empties_the_forms_exchange_field() {
        let html = ExchangeNotice {
            exchange: None,
            publishes: false,
            noun: "",
            path: "",
            oob: true,
        }
        .render_once()
        .unwrap();

        check!(html.contains(
            r#"<input type="hidden" id="submission-exchange-field" name="exchange" value="" hx-swap-oob="true">"#
        ));
        check!(!html.contains("adding this"));
    }

    #[test]
    fn a_remembered_exchange_lapses_once_left_unused() {
        let used: jiff::Timestamp = "2026-11-11T09:00:00Z".parse().unwrap();
        let remembered = RememberedExchange {
            path_id: "42".to_string(),
            used,
        };

        check!(!remembered.lapsed("2026-11-11T13:00:00Z".parse().unwrap()));
        check!(remembered.lapsed("2026-11-11T13:00:01Z".parse().unwrap()));
    }

    #[test]
    fn signing_in_returns_to_the_same_exchange() {
        let query = AddQuery {
            exchange: Some("42".to_string()),
        };

        let html = SignIn::new("Add Your Project", "a project", "/add/project", &query)
            .render_once()
            .unwrap();

        check!(html.contains(r#"<h1 class="add-form-title">Add Your Project</h1>"#));
        check!(html.contains(
            "You need a free SciStarter account to add a project. Log in or sign up, and you'll come right back here."
        ));
        check!(html.contains(
            r#"<a href="/login?action=login&amp;next=%2Fadd%2Fproject%3Fexchange%3D42">Log in</a>"#
        ));
        check!(html.contains(
            r#"<a href="/login?action=signup&amp;next=%2Fadd%2Fproject%3Fexchange%3D42">Sign up</a>"#
        ));
    }

    /// The toggle's radio for a mode, as `picker` renders it.
    fn toggle_radio(html: &str, value: &str) -> Option<String> {
        let start = html.find(&format!(
            r#"<input type="radio" name="location_mode" value="{value}""#
        ))?;
        let end = start + html[start..].find('>')?;
        Some(html[start..=end].to_string())
    }

    fn picker(mode: &str) -> LocationPicker {
        LocationPicker::build(mode, "", "", "", "", "", "", "", "", "", "", "")
    }

    #[test]
    fn the_kind_of_venue_is_asked_under_the_location_note() {
        let venues = vec![
            ChoiceValue::sample(ChoiceList::EventVenue, "library", "Library", Some(406)),
            ChoiceValue::sample(
                ChoiceList::EventVenue,
                "museum-event",
                "Museum event",
                Some(190),
            ),
        ];
        let html = picker("in_person")
            .for_events()
            .with_venues(venues.clone(), "library")
            .render_once()
            .unwrap();

        // The kind of venue follows the note, as the event page lists them.
        let at = |text: &str| html.find(text).unwrap();
        let kind = at("<legend>Kind of venue</legend>");
        check!(at("Venue &amp; address details") < at(r#"data-mode="region""#));
        check!(at(r#"data-mode="region""#) < at("Location note"));
        check!(at("Location note") < kind);
        check!(!html.contains("data-mode-link"));
        // One answer, or none of them.
        check!(html.contains(r#"type="radio" name="venue" value="library" checked"#));
        check!(html.contains(r#"type="radio" name="venue" value="museum-event">"#));
        check!(html.contains(r#"type="radio" name="venue" value="">"#));
        check!(kind < at("None of these"));

        // Nothing is picked until one is; "None of these" takes a pick back.
        let html = picker("in_person")
            .for_events()
            .with_venues(venues, "")
            .render_once()
            .unwrap();
        check!(!html.contains(r#"name="venue" value="library" checked"#));
        check!(html.contains(r#"type="radio" name="venue" value="">"#));

        let html = picker("in_person")
            .with_venues(Vec::new(), "")
            .render_once()
            .unwrap();
        check!(!html.contains("Kind of venue"));
    }

    /// An event's location note is offered once it's held in person, as
    /// orrery's form offers it: not online, nor before the question is
    /// answered.
    #[test]
    fn only_an_event_in_person_is_asked_a_location_note() {
        let note = |html: &str| {
            let at = html
                .find(r#"<details class="quiet-disclosure location-note""#)
                .unwrap();
            html[at..at + html[at..].find('>').unwrap()].to_string()
        };

        let online_event = picker("online").for_events().render_once().unwrap();
        check!(note(&online_event).contains(" data-in-person-note"));
        check!(note(&online_event).ends_with(" hidden"));

        let unanswered_event = picker("").for_events().render_once().unwrap();
        check!(note(&unanswered_event).ends_with(" hidden"));

        for mode in ["in_person", "region", "anywhere"] {
            let in_person_event = picker(mode).for_events().render_once().unwrap();
            check!(note(&in_person_event).contains(" data-in-person-note"));
            check!(!note(&in_person_event).ends_with(" hidden"), "{mode}");
        }

        // A project joined online may still say where.
        let online_project = picker("online").render_once().unwrap();
        check!(!note(&online_project).contains("data-in-person-note"));
        check!(!note(&online_project).ends_with(" hidden"));
    }

    #[test]
    fn an_area_may_be_said_in_a_location_note() {
        let note_open = |html: &str| {
            let at = html
                .find(r#"<details class="quiet-disclosure location-note""#)
                .unwrap();
            html[at..at + html[at..].find('>').unwrap()].contains(" open")
        };
        let html = picker("region").for_events().render_once().unwrap();
        check!(html.contains("Mark the area on the map, describe it in a location note, or both."));
        check!(html.contains("<summary>+ Add a location note</summary>"));
        check!(!note_open(&html));
        check!(html.contains(r#"data-problem-for="regions" aria-describedby="regions-help""#));

        // Refused without either, both are marked, and the note is open.
        let error = FormError::missing("regions", "Mark the area.").also("location_description");
        let html = picker("region")
            .for_events()
            .errors(&error.into())
            .render_once()
            .unwrap();
        check!(note_open(&html));
        check!(html.contains(
            r#"data-problem-for="regions" aria-invalid="true" aria-describedby="regions-problem regions-help""#
        ));
        check!(html.contains(r#"<p id="regions-problem" class="field-problem" data-for="regions location_description">"#));
    }

    #[test]
    fn an_event_is_asked_no_link_with_its_location() {
        let html = picker("online").for_events().render_once().unwrap();
        check!(!html.contains(r#"name="url""#));
        check!(!html.contains("virtual_join"));

        let html = picker("online").render_once().unwrap();
        check!(html.matches(r#"name="url""#).count() == 1);
    }

    #[test]
    fn words_left_in_the_place_search_stay_there() {
        let html = picker("in_person")
            .with_place_query("Shedd \"Aquarium\"")
            .render_once()
            .unwrap();
        check!(html.contains(r#"name="place_query" value="Shedd &quot;Aquarium&quot;""#));
    }

    #[test]
    fn the_toggle_is_in_person_or_virtual() {
        let html = picker("").for_events().render_once().unwrap();
        check!(html.contains("How will people attend?"));
        for (value, label) in [("in_person", "In person"), ("online", "Virtual")] {
            let radio = toggle_radio(&html, value).unwrap();
            check!(radio.contains(" required"));
            check!(!radio.contains(" checked"));
            check!(html.contains(&format!("<span>{label}</span>")));
        }
        check!(html.matches(r#"name="location_mode""#).count() == 2);
        check!(!html.contains("Hybrid"));

        let html = picker("").render_once().unwrap();
        check!(html.matches(r#"name="location_mode""#).count() == 2);
        check!(!html.contains("Anywhere in the world"));
        check!(!html.contains("Where does it take place?"));
    }

    #[test]
    fn an_in_person_event_is_asked_where_it_takes_place() {
        let place = |html: &str, value: &str| {
            let start = html
                .find(&format!(
                    r#"<input type="radio" name="location_place" value="{value}""#
                ))
                .unwrap();
            html[start..start + html[start..].find('>').unwrap()].to_string()
        };

        // Asked once In person is chosen, under how people attend and before
        // the place search, each answer with its note under its words.
        let html = picker("").for_events().render_once().unwrap();
        check!(html.contains(
            r#"<fieldset class="choice-group" data-only-mode="in_person region anywhere" hidden>"#
        ));
        let at = |text: &str| html.find(text).unwrap();
        check!(at("How will people attend?") < at("Where does it take place?"));
        check!(at("Where does it take place?") < at("Event location"));
        check!(html.contains(
            r#"<span>At one place<span class="radio-option-note">A venue, park, or other address people come to</span></span>"#
        ));
        check!(html.contains("Across an area"));
        check!(html.contains("Anywhere in the world"));
        check!(!html.contains("People take part in person wherever they are"));

        // The answer is the mode the In person answer submits.
        for mode in ["in_person", "region", "anywhere"] {
            let html = picker(mode).for_events().render_once().unwrap();
            check!(html.contains(
                r#"<fieldset class="choice-group" data-only-mode="in_person region anywhere" >"#
            ));
            for (value, _, _) in crate::component::location_picker::PLACE_ANSWERS {
                let radio = place(&html, value);
                check!(radio.contains(" data-mode-choice"));
                check!(
                    radio.contains(" checked") == (value == mode),
                    "{mode}: {radio}"
                );
            }
        }
    }

    #[test]
    fn the_toggle_shows_in_person_for_a_region_or_anywhere() {
        for mode in ["region", "anywhere"] {
            let html = picker(mode).for_events().render_once().unwrap();
            let radio = toggle_radio(&html, mode).unwrap();
            check!(radio.contains(" data-in-person"), "{mode}");
            check!(radio.contains(" checked"), "{mode}");
            check!(toggle_radio(&html, "in_person").is_none(), "{mode}");
        }
    }

    #[test]
    fn a_refused_mode_marks_the_toggle() {
        let error = FormError::at("location_mode", "Choose how people will attend.");
        let html = picker("")
            .for_events()
            .errors(&error.into())
            .render_once()
            .unwrap();
        for value in ["in_person", "online"] {
            check!(
                toggle_radio(&html, value)
                    .unwrap()
                    .contains(r#"aria-invalid="true""#)
            );
        }
    }

    #[test]
    fn the_address_disclosure_reads_as_a_link_until_a_place_is_picked() {
        let html = picker("in_person").render_once().unwrap();
        check!(html.contains(r#"<span class="place-summary" data-place-summary hidden></span>"#));
        check!(html.contains(
            r#"<span class="place-summary-action" data-place-summary-action>Venue &amp; address details</span>"#
        ));
    }
}
