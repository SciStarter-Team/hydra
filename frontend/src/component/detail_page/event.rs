//! An event's page, in the look Darlene approved for orrery's (src/event/
//! page.rs there): its picture and details in one column, and beside them a
//! panel of when and where, who may come, what it costs, and the way to go.
//! The page isn't edited in place: its editors are shown the way to the
//! event form ([`crate::event::form`]).

use std::sync::Arc;

use anyhow::Error;
use common::{
    message::user::{BasicInfo, BookmarkCheckRequest, BookmarkCheckResponse, UserInfo},
    service::request,
};
use jiff::Timestamp;
use poem::web::Path;
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    DESCRIPTION_LIMIT, DetailPageKind, PageHead, Representation, SaveState, edit_permission,
    json_ld, markdown_response, page_response, summary_of,
};
use crate::{
    component::Head,
    entity::{Entity, EntityKind},
    event::{
        EventStatus,
        calendar::CalendarEntry,
        detail::{Action, EventDetail, Place},
        session::Session,
    },
    local_time::Clocks,
    middleware::authorization::Authenticated,
    share::{EventState, ShareControl, ShareKind, shared_url},
};

/// How many of an event's dates its page lists outright; the rest wait
/// behind "Show N more dates", as orrery's page has them.
const DATES_SHOWN: usize = 2;

/// The page of the event `target_id`, at `slug`, before it's loaded.
pub struct EventPage {
    pub target_id: Ulid,
    pub slug: String,
    /// Whether the page is published.
    pub published: bool,
    /// Whether the page was opened straight after the event was submitted
    /// for review ([`super::NEW_SUBMISSION_QUERY`]), which thanks the
    /// submitter.
    pub new_submission: bool,
}

impl EventPage {
    /// The whole page, served at `path`, in the form asked for.
    pub async fn response(
        self,
        user_info: Option<Arc<BasicInfo>>,
        path: String,
        representation: Representation,
    ) -> Result<poem::Response, Error> {
        let content = self.prepare(user_info.as_deref()).await?;
        let event = &content.event;

        if representation == Representation::Markdown {
            return markdown_response(
                crate::event::markdown::page(event, content.now),
                &event.page_url(),
            );
        }

        let page = PageHead {
            title: event.name.clone(),
            description: meta_description(event),
            image: event.image.clone(),
            canonical: event.page_url(),
            markdown: Some(crate::event::markdown::path(&event.slug)),
            structured_data: crate::event::schema_org::described(event).map(|data| json_ld(&data)),
            indexable: true,
        };

        page_response(content, Head::default(), page, path, user_info).await
    }

    /// The page's content, for `user`.
    pub async fn prepare(self, user: Option<&BasicInfo>) -> Result<EventPageContent, Error> {
        let (can_edit, is_staff) =
            edit_permission(user, DetailPageKind::Event.page(self.target_id)).await?;
        let (event, saved) = tokio::try_join!(
            EventDetail::load(self.target_id, &self.slug, self.published, is_staff),
            saved(user, self.target_id),
        )?;

        Ok(EventPageContent {
            new_submission: self.new_submission && can_edit && !event.publish_status.is_published(),
            event,
            can_edit,
            saved,
            now: Timestamp::now(),
        })
    }
}

/// What the page says it's about, to search engines and the sites it's
/// shared on: its description, cut short; else who presents it.
pub fn meta_description(event: &EventDetail) -> String {
    let about = summary_of(
        &crate::rich_text::plain_text(&event.description),
        DESCRIPTION_LIMIT,
    );
    if about.is_empty() && !event.presenter.is_empty() {
        format!("Presented by {}", event.presenter)
    } else {
        about
    }
}

/// Whether `user` saved the page of `target`.
async fn saved(user: Option<&BasicInfo>, target: Ulid) -> Result<SaveState, Error> {
    let Some(user) = user else {
        return Ok(SaveState::SignedOut);
    };
    let reply: BookmarkCheckResponse = request(
        "user.bookmarks.check",
        BookmarkCheckRequest {
            user_id: user.user_id,
            project_id: target.to_string(),
        },
    )
    .await?;
    Ok(SaveState::of(true, reply.has_bookmark))
}

/// GET `/events/:slug/calendar/:session` -- session `session` (its place
/// among the event's sessions, earliest first) as an iCalendar file, for a
/// visitor who may see the event.
#[poem::handler]
pub async fn calendar_file(
    Authenticated(user_info): Authenticated,
    session: &poem::session::Session,
    Path((slug, index)): Path<(String, usize)>,
) -> poem::Result<poem::Response> {
    let entity = Entity::shown(&slug, EntityKind::Event, user_info.as_deref(), session).await?;
    let not_found = || poem::Error::from_status(poem::http::StatusCode::NOT_FOUND);
    let target = entity.target().as_ulid().ok_or_else(not_found)?;
    let is_staff = user_info.as_deref().is_some_and(|user| user.is_staff());
    let event = EventDetail::load(target, entity.slug(), entity.publish(), is_staff).await?;
    let chosen = event.sessions.get(index).ok_or_else(not_found)?;

    let location = event.location_line();
    let page = event.page_url();
    let ics = CalendarEntry {
        title: &event.name,
        session: chosen,
        location: &location,
        page: &page,
    }
    .ics(&event.session_uid(chosen), Timestamp::now());

    Ok(poem::Response::builder()
        .content_type("text/calendar; charset=utf-8")
        .header(
            poem::http::header::CONTENT_DISPOSITION,
            format!(r#"attachment; filename="{}.ics""#, event.slug),
        )
        .header(poem::http::header::CACHE_CONTROL, "no-store")
        .body(ics))
}

#[derive(TemplateOnce)]
#[template(path = "pages/event_page_content.stpl.html")]
pub struct EventPageContent {
    pub event: EventDetail,

    /// Whether the visitor may edit it, which shows them the way to.
    pub can_edit: bool,

    /// Whether the page thanks the person who just submitted it for review:
    /// it was opened from the add form ([`super::NEW_SUBMISSION_QUERY`]) by
    /// someone who may edit it, and it isn't published yet. Something the
    /// add published at once has no review to wait for.
    pub new_submission: bool,

    pub saved: SaveState,
    pub now: Timestamp,
}

impl EventPageContent {
    /// The event's clocks, its venue's, or the viewer's when it has none.
    fn clocks(&self) -> Clocks<'_> {
        Clocks::of(self.event.zone.as_ref())
    }

    /// Where the event stands now, for a post about it.
    fn state(&self) -> EventState {
        match self.event.status {
            EventStatus::Cancelled => EventState::Cancelled,
            _ if self.event.upcoming_sessions(self.now).next().is_none() => EventState::Past,
            _ => EventState::Upcoming,
        }
    }

    /// The page's Share control.
    fn share(&self) -> ShareControl<'_> {
        let event = &self.event;
        let state = self.state();
        ShareControl {
            kind: ShareKind::Event,
            url: shared_url(&event.page_url(), event.updated),
            name: &event.name,
            description: meta_description(event),
            image: &event.image,
            when: match state {
                EventState::Upcoming => event
                    .upcoming_sessions(self.now)
                    .next()
                    .map(|(_, session)| session.first_day_short(event.zone.as_ref())),
                EventState::Past | EventState::Cancelled => None,
            },
            state: Some(state),
            handles: event.handles.clone(),
            target: event.event_id,
        }
    }

    /// Session `session` as a calendar entry.
    fn calendar_entry<'a>(
        &'a self,
        session: &'a Session,
        location: &'a str,
        page: &'a str,
    ) -> CalendarEntry<'a> {
        CalendarEntry {
            title: &self.event.name,
            session,
            location,
            page,
        }
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::{
        component::detail_page::{PublishStatus, address::Address},
        event::{admission::Admission, detail::tests::hike, registration::Registration},
    };

    fn content(event: EventDetail) -> EventPageContent {
        EventPageContent {
            event,
            can_edit: false,
            new_submission: false,
            saved: SaveState::SignedOut,
            now: "2026-11-24T12:00:00Z".parse().unwrap(),
        }
    }

    /// A post about an upcoming event invites people on its next day; one
    /// about an event that's over, or cancelled, doesn't.
    #[test]
    fn the_share_control_says_where_the_event_stands() {
        let mut event = hike();
        event.updated = Some(Timestamp::from_second(36).unwrap());
        let page = content(event.clone());
        let share = page.share();
        check!(share.url == format!("{}?v=10", page.event.page_url()));
        check!(share.state == Some(EventState::Upcoming));
        check!(share.when.as_deref() == Some("Nov 25"));

        let over = EventPageContent {
            now: "2026-11-26T12:00:00Z".parse().unwrap(),
            ..content(event.clone())
        };
        check!(over.share().state == Some(EventState::Past));
        check!(over.share().when == None);

        event.status = EventStatus::Cancelled;
        let cancelled = content(event);
        check!(cancelled.share().state == Some(EventState::Cancelled));
        check!(cancelled.share().when == None);

        let html = page.render_once().unwrap();
        check!(html.contains(r#"<scistarter-share kind="event""#));
        check!(!html.contains("/share\""));
    }

    /// An event's calendar files and form are at addresses under its page's,
    /// which a route of their own answers ahead of the pages' catch-all.
    #[tokio::test]
    async fn an_events_own_addresses_are_routed_ahead_of_its_page() {
        use poem::{Route, get, handler, test::TestClient};

        #[handler]
        fn page(Path(slug): Path<String>) -> String {
            format!("page {slug}")
        }

        #[handler]
        fn calendar(Path((slug, index)): Path<(String, usize)>) -> String {
            format!("calendar {slug} {index}")
        }

        let app = Route::new()
            .at("/events/:slug/calendar/:session", get(calendar))
            .at("/events/*slug", get(page));
        let client = TestClient::new(app);

        let answer = |path: &'static str| {
            let client = &client;
            async move {
                client
                    .get(path)
                    .send()
                    .await
                    .0
                    .into_body()
                    .into_string()
                    .await
                    .unwrap()
            }
        };
        check!(answer("/events/beach-hike").await == "page beach-hike");
        check!(answer("/events/beach-hike.md").await == "page beach-hike.md");
        check!(answer("/events/beach-hike/calendar/2").await == "calendar beach-hike 2");
    }

    #[test]
    fn the_panel_offers_registration_and_a_calendar() {
        let mut event = hike();
        event.url = Some("https://parks.ny.gov/hike".into());
        event.registration.ticket_url = "https://tickets.example/hike".into();
        event.who = crate::audience::Who {
            audience: crate::audience::Audience {
                specific: true,
                groups: vec![crate::audience::tests::group(
                    "girl-scouts",
                    "Girl Scouts",
                    crate::audience::AudienceKind::Partner,
                )],
                ages: Vec::new(),
                details: String::new(),
            },
            bands: crate::audience::tests::bands(),
        };

        let html = content(event).render_once().unwrap();

        check!(html.contains(r#"href="https://tickets.example/hike""#));
        check!(html.contains("Register"));
        check!(html.contains("Girl Scouts"));
        check!(html.contains("calendar.google.com"));
        check!(html.contains(r#"href="/events/beach-hike/calendar/0""#));
        // The webpage the button doesn't lead to is linked under it.
        check!(html.contains(r#"event__webpage" href="https://parks.ny.gov/hike""#));
        check!(!html.contains("<dt>Event webpage"));
        check!(!html.contains("Registration link"));
        check!(!html.contains("Edit this event"));
    }

    /// Where the bar along the window's foot begins.
    const BAR: &str = r#"<div class="detail__bar""#;

    #[test]
    fn the_bar_offers_the_panels_button_with_what_it_costs_and_when() {
        let mut event = hike();
        event.registration.ticket_url = "https://tickets.example/hike".into();
        event.registration.registration = Some(Registration::Required);
        event.admission.admission = Some(Admission::Free);
        let html = content(event).render_once().unwrap();

        check!(html.contains(BAR));
        check!(
            html.matches(r#"class="detail__primary" href="https://tickets.example/hike""#)
                .count()
                == 2
        );
        let bar = &html[html.find(BAR).unwrap()..];
        check!(bar.contains(r#"<p class="detail__bar-title">Beach Hike</p>"#));
        // What it costs first, then when it next is.
        check!(bar.contains(r#"<p class="detail__bar-line">Free &middot; <time"#));
    }

    #[test]
    fn an_event_with_nowhere_to_go_has_no_bar() {
        check!(!content(hike()).render_once().unwrap().contains(BAR));
    }

    #[test]
    fn the_dates_after_the_soonest_few_are_a_click_away() {
        let mut event = hike();
        let first = event.sessions[0].clone();
        let on = |days: i64| {
            let mut session = first.clone();
            session.begin += jiff::SignedDuration::from_hours(24 * days);
            session.end += jiff::SignedDuration::from_hours(24 * days);
            session
        };
        event.sessions = (0..2).map(on).collect();
        let html = content(event.clone()).render_once().unwrap();
        check!(html.matches(r#"<li class="event__session">"#).count() == 2);
        check!(!html.contains("event__later"));

        event.sessions = (0..3).map(on).collect();
        let html = content(event.clone()).render_once().unwrap();
        check!(html.contains("Show 1 more date</span>"));

        event.sessions = (0..5).map(on).collect();
        let html = content(event).render_once().unwrap();
        let (shown, later) = html
            .split_once(r#"<details class="event__later">"#)
            .unwrap();
        check!(shown.matches(r#"<li class="event__session">"#).count() == 2);
        check!(later.matches(r#"<li class="event__session">"#).count() == 3);
        check!(later.contains("Show 3 more dates</span>"));
        check!(later.contains("Show fewer dates"));
    }

    /// Each date's hours are marked for the page's script, which says them
    /// once, on the line it's given under the dates, when every date shares
    /// them; an event of one date has no such line.
    #[test]
    fn the_hours_dates_share_have_a_line_to_be_said_on() {
        let mut event = hike();
        let html = content(event.clone()).render_once().unwrap();
        check!(!html.contains("data-shared-hours"));

        let first = event.sessions[0].clone();
        let mut next = first.clone();
        next.begin += jiff::SignedDuration::from_hours(24);
        next.end += jiff::SignedDuration::from_hours(24);
        event.sessions = vec![first, next];
        let html = content(event).render_once().unwrap();
        check!(
            html.matches(r#"<div class="detail__fact" data-session-hours>"#)
                .count()
                == 2
        );
        let shared = html.find(r#"<div class="detail__fact" hidden data-shared-hours>"#);
        check!(shared.is_some());
        check!(html.rfind("data-session-hours") < shared);
    }

    #[test]
    fn only_the_first_date_has_the_calendar_and_clock_icons() {
        let mut event = hike();
        let first = event.sessions[0].clone();
        event.sessions = (0..5)
            .map(|days: i64| {
                let mut session = first.clone();
                session.begin += jiff::SignedDuration::from_hours(24 * days);
                session.end += jiff::SignedDuration::from_hours(24 * days);
                session
            })
            .collect();
        let html = content(event).render_once().unwrap();
        let dates: Vec<&str> = html
            .split(r#"<li class="event__session">"#)
            .skip(1)
            .map(|rest| rest.split("</li>").next().unwrap())
            .collect();
        let clock = r#"<path d="M12 7v5l3 2"/>"#;

        check!(dates.len() == 5);
        check!(dates[0].contains("event__icon--date"));
        check!(dates[0].contains(clock));
        for date in &dates[1..] {
            check!(!date.contains("event__icon--date"));
            check!(!date.contains(clock));
            check!(date.contains(r#"<span class="event__date">"#));
        }
    }

    #[test]
    fn an_editor_is_shown_the_way_to_the_form() {
        let mut page = content(hike());
        page.can_edit = true;

        let html = page.render_once().unwrap();

        check!(html.contains(r#"href="/events/beach-hike/edit""#));
    }

    #[test]
    fn an_unlisted_event_says_so_over_its_name() {
        let mut event = hike();
        event.publish_status = PublishStatus::NotYetPublished;

        let html = content(event).render_once().unwrap();

        check!(html.contains("Not yet published"));
        // Nobody else can see it yet, so it's neither saved, shared nor
        // put on a calendar.
        check!(!html.contains(r#"<div class="detail__actions">"#));
        check!(!html.contains("/share"));
        check!(
            content(hike())
                .render_once()
                .unwrap()
                .contains(r#"<div class="detail__actions">"#)
        );
    }

    #[test]
    fn a_venue_is_written_as_an_address() {
        let mut event = hike();
        event.place = Place::Venue {
            address: Address {
                name: "Wildwood State Park".into(),
                street: "1368 Sound Avenue".into(),
                city: "Calverton".into(),
                state: "New York".into(),
                zip: "11933".into(),
                country: String::new(),
            },
            point: None,
            also_online: true,
        };

        event.location_note = "Wildwood State Park".into();

        let html = content(event).render_once().unwrap();

        // A line to each part, none of them bold, in one paragraph.
        check!(html.contains(
            "<p>Wildwood State Park<br>1368 Sound Avenue<br>Calverton, New York 11933</p>"
        ));
        check!(html.contains("<p>Also virtual</p>"));
        // A note that says again what the address does isn't said twice.
        check!(!html.contains(r#"<p class="detail__note">Wildwood"#));
        // How people attend, over the name.
        let attendance = html.find(r#"<p class="event__attendance">"#).unwrap();
        check!(html[attendance..].contains("<span>Hybrid</span>"));
        check!(Some(attendance) < html.find(r#"<h1 class="detail__title">"#));
    }

    /// An area's map waits behind "View map…", and nothing of the map is
    /// fetched until it's asked for.
    #[test]
    fn an_areas_map_waits_to_be_asked_for() {
        let mut event = hike();
        event.place = Place::Area {
            label: "Long Island".into(),
            coverage: Some(r#"{"type":"MultiPolygon","coordinates":[]}"#.into()),
            address: Address::default(),
            stands_for: Vec::new(),
        };

        let html = content(event.clone()).render_once().unwrap();

        check!(html.contains("<p>Long Island</p>"));
        check!(html.contains(r#"data-coverage-map="coverage-geojson">View map&hellip;</a>"#));
        check!(html.contains(r#"<div class="ss-map reset-exempt" id="coverage-map" hidden>"#));
        check!(!html.contains("data-region"));

        event.place = Place::Area {
            label: "Long Island".into(),
            coverage: None,
            address: Address::default(),
            stands_for: Vec::new(),
        };
        let html = content(event).render_once().unwrap();
        check!(!html.contains("coverage-map"));
        check!(!html.contains("area-map.js"));
    }

    /// The details under the description come in the order the form asks
    /// them.
    #[test]
    fn the_rows_come_in_the_order_the_form_asks_them() {
        use crate::{choice::ChoiceList, search::link::tests::event_link};

        let mut event = hike();
        event.venues = vec![event_link(ChoiceList::EventVenue, "park", "Park")];
        event.topics = vec![event_link(ChoiceList::Topic, "ocean", "Ocean")];
        event.formats = vec![event_link(ChoiceList::EventFormat, "talk", "Talk")];
        event.programs = vec![event_link(
            ChoiceList::EventProgram,
            "csm",
            "Citizen Science Month",
        )];
        event.tags = vec!["beach".into()];

        let html = content(event).render_once().unwrap();
        let at = |row: &str| html.find(&format!("<dt>{row}</dt>")).unwrap();

        check!(at("Kind of venue") < at("Topics"));
        check!(at("Topics") < at("Event format"));
        check!(at("Event format") < at("Featured events &amp; programs"));
        check!(at("Featured events &amp; programs") < at("Tags"));
    }

    /// After what it's about, the related projects, then the related
    /// events: the larger event, then those part of it that aren't over.
    /// Then the kinds of venue and topics. Nothing over its name, as
    /// orrery's page has it.
    #[test]
    fn its_related_projects_and_events_come_first_among_its_rows() {
        use crate::component::detail_page::parent::Parent;

        let mut event = hike();
        event.part_of = Some(Parent {
            name: "Ocean Week".into(),
            path: "/events/ocean-week".into(),
            is_event: true,
            sessions: vec![crate::event::session::Session {
                begin: "2026-12-21T17:00:00Z".parse().unwrap(),
                end: "2027-05-31T17:00:00Z".parse().unwrap(),
            }],
        });
        event.projects = vec![
            crate::event::detail::LinkedProject {
                name: "Land Cover".into(),
                path: "/projects/land-cover".into(),
            },
            crate::event::detail::LinkedProject {
                name: "Cloud Watch".into(),
                path: "/projects/cloud-watch".into(),
            },
        ];
        event.parts = vec![
            crate::component::detail_page::events::tests::listed("Dune Walk", Some(26)),
            crate::component::detail_page::events::tests::listed("Long Ago", Some(2)),
        ];

        let html = content(event).render_once().unwrap();
        let at = |text: &str| html.find(text).unwrap();

        check!(!html.contains("Part of"));
        check!(!html.contains("Take part through"));
        check!(!html.contains("Events in "));
        check!(
            at(r#"<dl class="detail__rows">"#) < at("<dt>Related citizen science projects</dt>")
        );
        check!(at("<dt>Related citizen science projects</dt>") < at("<dt>Related events</dt>"));
        check!(html.contains(
            r#"<dd><ul><li><a href="/projects/land-cover">Land Cover</a></li><li><a href="/projects/cloud-watch">Cloud Watch</a></li></ul></dd>"#
        ));
        check!(html.contains(
            r#"<dd><ul><li><a href="/events/ocean-week">Ocean Week</a></li><li><a href="/events/dune-walk">Dune Walk</a></li></ul></dd>"#
        ));
        check!(!html.contains("/events/long-ago"));
    }

    #[test]
    fn an_event_with_nothing_related_shows_none_of_it() {
        let html = content(hike()).render_once().unwrap();
        check!(!html.contains("Related project"));
        check!(!html.contains("Related event"));
    }

    #[test]
    fn a_date_that_is_over_is_marked_so() {
        let html = EventPageContent {
            now: "2026-11-26T12:00:00Z".parse().unwrap(),
            ..content(hike())
        }
        .render_once()
        .unwrap();

        check!(html.contains(r#"<li class="event__session event__session--over">"#));
        check!(html.contains(r#"<span class="event__over">(ended)</span>"#));
    }

    #[test]
    fn a_visitor_signed_out_is_asked_to_sign_in_to_save() {
        let html = content(hike()).render_once().unwrap();

        check!(html.contains(
            r#"<a class="detail__link-action" id="detail-save" href="/login?next=%2Fevents%2Fbeach-hike" data-open-dialog="detail-sign-in" data-sign-in="save" aria-haspopup="dialog">"#
        ));
        check!(html.contains(r#"id="detail-sign-in""#));
        check!(html.contains("Save this event"));
        check!(html.contains("Create a free SciStarter account to save events"));
    }

    #[test]
    fn the_description_is_cut_for_previews_else_the_presenter_is_named() {
        let mut event = hike();
        event.presenter = "Wildwood State Park".into();
        check!(meta_description(&event) == "Presented by Wildwood State Park");

        event.description = "word ".repeat(60);
        let description = meta_description(&event);
        check!(description.ends_with('…'));
        check!(description.chars().count() <= DESCRIPTION_LIMIT);
    }
}
