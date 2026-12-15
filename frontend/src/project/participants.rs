//! `/projects/<slug>/participants`: the Volunteer Manager, as orrery's tab
//! has it, for the people who may edit a project and for SciStarter's
//! staff. It lists the project's participants ([`roster`]), filtered and
//! sorted as its editors ask, a page at a time; stars them, to find them
//! again; and writes to them, as the project, those checked or everyone
//! the filters choose.

pub mod roster;

use anyhow::Error;
use common::{
    message::{
        forum::{SendBulkMessage, SendBulkResponse},
        participants::{ParticipantKind, RosterFilters, SortOrder, StarRequest},
        user::BasicInfo,
    },
    service::request,
    shared::db,
};
use jiff::Timestamp;
use poem::{
    IntoResponse, Response, handler,
    http::StatusCode,
    web::{Html, Path, Query},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use std::{collections::HashSet, sync::Arc};
use ulid::Ulid;

use self::roster::{PAGE_SIZE, Row, SortBy};
use crate::{
    component::{
        Head,
        compose::{Compose, RECIPIENT_REFUSES, Written},
    },
    form::empty_as_none,
    htmx::from_htmx,
    middleware::authorization::Authenticated,
    number::thousands,
    profile::NO_NAME,
    project::editor_nav::{EditorFrame, EditorPage, Gate, gate},
};

/// The path of a project's Volunteer Manager.
fn path(slug: &str) -> String {
    EditorPage::Participants.path(slug)
}

/// Whether the starred, the unstarred, or both are listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Starred {
    #[default]
    Either,
    Starred,
    Unstarred,
}

impl Starred {
    const ALL: [Starred; 3] = [Starred::Either, Starred::Starred, Starred::Unstarred];

    fn label(self) -> &'static str {
        match self {
            Starred::Either => "Starred or not",
            Starred::Starred => "Starred only",
            Starred::Unstarred => "Unstarred only",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Starred::Either => "either",
            Starred::Starred => "starred",
            Starred::Unstarred => "unstarred",
        }
    }

    fn of(key: &str) -> Starred {
        Starred::ALL
            .into_iter()
            .find(|starred| starred.key() == key)
            .unwrap_or_default()
    }

    /// As the roster filters on it.
    fn filter(self) -> Option<bool> {
        match self {
            Starred::Either => None,
            Starred::Starred => Some(true),
            Starred::Unstarred => Some(false),
        }
    }
}

/// What the list shows: the filters applied, the order, and the page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct View {
    #[serde(deserialize_with = "empty_as_none")]
    relation: Option<ParticipantKind>,
    #[serde(deserialize_with = "starred_or_either")]
    starred: Starred,
    q: String,
    #[serde(deserialize_with = "empty_as_none")]
    sort: Option<SortBy>,
    #[serde(deserialize_with = "empty_as_none")]
    order: Option<SortOrder>,

    /// From 1.
    #[serde(deserialize_with = "common::serde_utils::deserialize_empty_string_as_none")]
    page: Option<u32>,
}

/// A `starred` as given, anything it isn't being either.
fn starred_or_either<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Starred, D::Error> {
    Ok(Starred::of(&String::deserialize(deserializer)?))
}

impl View {
    fn filters(&self) -> RosterFilters {
        RosterFilters {
            kind: self.relation,
            starred: self.starred.filter(),
            search: self.q.trim().to_owned(),
        }
    }

    fn sort(&self) -> SortBy {
        self.sort.unwrap_or_default()
    }

    fn order(&self) -> SortOrder {
        self.order.unwrap_or_else(|| self.sort().natural())
    }

    /// From 0.
    fn page(&self) -> u32 {
        self.page.unwrap_or(1).max(1) - 1
    }

    /// Where this view of project `slug`'s list is.
    fn url(&self, slug: &str) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if let Some(relation) = self.relation {
            query.append_pair("relation", relation.key());
        }
        if self.starred != Starred::Either {
            query.append_pair("starred", self.starred.key());
        }
        if !self.q.trim().is_empty() {
            query.append_pair("q", self.q.trim());
        }
        if let Some(sort) = self.sort {
            query.append_pair("sort", sort.key());
        }
        if let Some(order) = self.order {
            query.append_pair("order", order.key());
        }
        if self.page() > 0 {
            query.append_pair("page", &(self.page() + 1).to_string());
        }
        let query = query.finish();
        let path = path(slug);
        if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        }
    }

    /// Sorted by `sort`: the other way, if it already is; otherwise its
    /// natural way. From the first page.
    fn sorted_by(&self, sort: SortBy) -> View {
        let order = if self.sort() == sort {
            self.order().reversed()
        } else {
            sort.natural()
        };
        View {
            sort: Some(sort),
            order: Some(order),
            page: None,
            ..self.clone()
        }
    }

    fn at_page(&self, index: u32) -> View {
        View {
            page: Some(index + 1),
            ..self.clone()
        }
    }

    /// The filters applied, each with the view without it.
    fn applied(&self) -> Vec<(String, View)> {
        let mut applied = Vec::new();
        let from_start = View {
            page: None,
            ..self.clone()
        };
        if let Some(relation) = self.relation {
            applied.push((
                relation.label().to_owned(),
                View {
                    relation: None,
                    ..from_start.clone()
                },
            ));
        }
        if self.starred != Starred::Either {
            applied.push((
                self.starred.label().to_owned(),
                View {
                    starred: Starred::Either,
                    ..from_start.clone()
                },
            ));
        }
        if !self.q.trim().is_empty() {
            applied.push((
                format!("\u{201c}{}\u{201d}", self.q.trim()),
                View {
                    q: String::new(),
                    ..from_start.clone()
                },
            ));
        }
        applied
    }

    /// Without its filters, as it was.
    fn unfiltered(&self) -> View {
        View {
            relation: None,
            starred: Starred::Either,
            q: String::new(),
            page: None,
            ..self.clone()
        }
    }
}

/// What the project asks of its participants: whether they're counted (an
/// affiliate's contributions are), and the consent statement they agree
/// to, as of when it last changed.
struct Terms {
    affiliate: bool,
    consent: Option<Option<Timestamp>>,
}

impl Terms {
    async fn load(project_id: Ulid) -> Result<Option<(String, Terms)>, Error> {
        let row = sqlx::query!(
            r#"SELECT "name", "is_affiliate" AS "is_affiliate: bool",
                      "consent_statement",
                      "consent_statement_date" AS "consent_statement_date: String"
               FROM "projects" WHERE "project_id" = ?"#,
            project_id.to_string(),
        )
        .fetch_optional(db())
        .await?;

        Ok(row.map(|row| {
            let asks = !row.consent_statement.trim().is_empty();
            let since = row
                .consent_statement_date
                .and_then(|since| since.parse::<Timestamp>().ok());
            (
                row.name,
                Terms {
                    affiliate: row.is_affiliate,
                    consent: asks.then_some(since),
                },
            )
        }))
    }
}

/// Whether consent given `consented` is to the statement as it is now, last
/// changed `since`.
fn consent_is_current(consented: Option<&str>, since: Option<Timestamp>) -> bool {
    match (consented.and_then(|at| at.parse::<Timestamp>().ok()), since) {
        (Some(consented), Some(since)) => consented > since,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// The columns the list shows, each sorting it: what the project asks of
/// its participants adds their contributions, and their consent.
fn columns(terms: &Terms) -> Vec<SortBy> {
    let mut columns = vec![
        SortBy::Name,
        SortBy::Relation,
        SortBy::Since,
        SortBy::LastActive,
        SortBy::Contacted,
    ];
    if terms.affiliate {
        columns.push(SortBy::Contributions);
    }
    if terms.consent.is_some() {
        columns.push(SortBy::Consent);
    }
    columns.push(SortBy::Starred);
    columns
}

fn column_label(column: SortBy) -> &'static str {
    match column {
        SortBy::Name => "Participant",
        SortBy::Relation => "Taking part",
        SortBy::Since => "Since",
        SortBy::LastActive => "Last active",
        SortBy::Contacted => "Last contacted",
        SortBy::Contributions => "Contributions",
        SortBy::Consent => "Consent",
        SortBy::Starred => "Starred",
    }
}

/// A participant's name as the list shows and announces it: one who has
/// given no name and has no handle is never called by their number, so the
/// list shows no numbers at all.
fn shown_name(name: &str) -> &str {
    if name.trim().is_empty() {
        NO_NAME
    } else {
        name
    }
}

/// A moment as the list shows its day: "Nov 16, 2026".
fn date(when: &str) -> String {
    match when.parse::<Timestamp>() {
        Ok(at) => at.strftime("%b %-d, %Y").to_string(),
        Err(_) => when.to_string(),
    }
}

/// The tab.
#[derive(TemplateOnce)]
#[template(path = "pages/project_participants_content.stpl.html")]
struct VolunteerManager {
    slug: String,
    view: View,
    rows: Vec<Row>,
    matching: u32,
    terms: Terms,
    message: Compose,

    /// How many pages list them.
    pages: u32,
}

fn message_form(slug: &str) -> Compose {
    Compose::new("volunteer-message", format!("{}/message", path(slug)))
        .in_dialog()
        .including("#volunteer-recipients")
}

#[handler]
pub async fn page(
    Path(slug): Path<String>,
    Query(view): Query<View>,
    Authenticated(user_info): Authenticated,
) -> Result<Response, Error> {
    let here = view.url(&slug);
    let (user, project_id) = match gate(&slug, &here, user_info).await? {
        Gate::Open {
            user,
            target: project_id,
        } => (user, project_id),
        Gate::Closed(response) => return Ok(response),
    };
    let form = message_form(&slug);
    render(slug, project_id, user, view, form).await
}

/// The tab of project `project_id`, whose slug is `slug`, for `user`, as
/// `view` shows it, with the message `form` as written.
async fn render(
    slug: String,
    project_id: Ulid,
    user: Arc<BasicInfo>,
    view: View,
    form: Compose,
) -> Result<Response, Error> {
    let here = view.url(&slug);
    let Some((name, terms)) = Terms::load(project_id).await? else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };

    let listed = roster::page(
        project_id,
        &view.filters(),
        view.sort(),
        view.order(),
        view.page(),
    )
    .await?;
    if listed.rows.is_empty() && view.page() > 0 {
        let first = View { page: None, ..view };
        return Ok(poem::web::Redirect::see_other(first.url(&slug)).into_response());
    }

    let content = VolunteerManager {
        message: form,
        pages: listed.matching.div_ceil(PAGE_SIZE),
        slug: slug.clone(),
        view,
        rows: listed.rows,
        matching: listed.matching,
        terms,
    };
    EditorFrame::of(
        &slug,
        project_id,
        EditorPage::Participants,
        "Volunteer Manager",
        name,
        content,
    )
    .await
    .respond(here, Head::default(), user)
    .await
}

/// A participant's star, which sets it the other way.
#[derive(TemplateOnce)]
#[template(path = "pages/project_participants_star.stpl.html")]
struct StarButton {
    slug: String,
    user: Ulid,
    name: String,
    relation: ParticipantKind,
    starred: bool,
}

#[derive(Debug, Deserialize)]
pub struct Starring {
    user: Ulid,
    relation: ParticipantKind,
    starred: bool,
}

/// `POST /projects/<slug>/participants/star`: stars or unstars a
/// participant, on the row they're listed by: their join, or their save.
#[handler]
pub async fn star(
    Path(slug): Path<String>,
    Authenticated(user_info): Authenticated,
    poem::web::Form(starring): poem::web::Form<Starring>,
) -> Result<Response, Error> {
    let project_id = match gate(&slug, &path(&slug), user_info).await? {
        Gate::Open {
            target: project_id, ..
        } => project_id,
        Gate::Closed(response) => return Ok(response),
    };
    let Some(participant) = roster::among(project_id, &[starring.user]).await?.pop() else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };

    let found: bool = request(
        "user.roster.star",
        StarRequest {
            project_id,
            user_id: participant.user_id,
            kind: starring.relation,
            starred: starring.starred,
        },
    )
    .await?;

    let button = StarButton {
        slug,
        user: participant.user_id,
        name: participant.name,
        relation: participant.kind,
        starred: if found {
            starring.starred
        } else {
            participant.starred
        },
    };
    Ok(Html(button.render_once()?).into_response())
}

/// Who a message from the tab goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Audience {
    /// Those checked in the list.
    Checked,

    /// Everyone the filters choose, on every page.
    Matching,
}

/// A message from the tab, as posted: what's written, who it's to, the view
/// it was written in, whose filters say who "everyone" is, and who the
/// list shows, whose "Last contacted" it brings up to date.
#[derive(Debug, Default, PartialEq, Eq)]
struct Posted {
    written: Written,
    audience: Option<Audience>,
    checked: Vec<Ulid>,
    shown: Vec<Ulid>,
    view: View,
}

impl Posted {
    fn parse(body: &[u8]) -> Posted {
        let mut posted = Posted::default();
        for (name, value) in url::form_urlencoded::parse(body) {
            match name.as_ref() {
                "subject" => posted.written.subject = value.into_owned(),
                "body" => posted.written.body = value.into_owned(),
                "audience" => {
                    posted.audience = match value.as_ref() {
                        "checked" => Some(Audience::Checked),
                        "matching" => Some(Audience::Matching),
                        _ => None,
                    }
                }
                "to" => posted.checked.extend(value.parse::<Ulid>().ok()),
                "shown" => posted.shown.extend(value.parse::<Ulid>().ok()),
                "relation" => posted.view.relation = ParticipantKind::from_key(&value),
                "starred" => posted.view.starred = Starred::of(&value),
                "q" => posted.view.q = value.into_owned(),
                _ => {}
            }
        }
        posted
    }
}

/// How many people one request to send a message carries.
const SEND_PART: usize = 500;

/// `POST /projects/<slug>/participants/message`: sends a message as the
/// project to the participants it's for: those checked, or everyone the
/// filters choose. Only participants are sent it, whoever else is named.
/// With htmx, the form says what came of it, and the list's "Last
/// contacted" of those it was sent to is brought up to date out of band;
/// otherwise the tab is shown again, with the form saying so, as the
/// filters posted with it list it.
#[handler]
pub async fn message(
    Path(slug): Path<String>,
    Authenticated(user_info): Authenticated,
    req: &poem::Request,
    body: Vec<u8>,
) -> Result<Response, Error> {
    let (user, project_id) = match gate(&slug, &path(&slug), user_info).await? {
        Gate::Open {
            user,
            target: project_id,
        } => (user, project_id),
        Gate::Closed(response) => return Ok(response),
    };
    let posted = Posted::parse(&body);
    let form = message_form(&slug);

    let recipients: Vec<Ulid> = match posted.audience {
        Some(Audience::Checked) => roster::among(project_id, &posted.checked)
            .await?
            .into_iter()
            .map(|p| p.user_id)
            .collect(),
        Some(Audience::Matching) => roster::everyone_matching(project_id, &posted.view.filters())
            .await?
            .into_iter()
            .map(|entry| entry.user_id)
            .collect(),
        None => Vec::new(),
    };
    let mut contacted: HashSet<Ulid> = HashSet::new();
    let outcome = if recipients.is_empty() {
        Err(match posted.audience {
            Some(Audience::Checked) | None => {
                "Please check the participants to send it to, or choose everyone listed."
            }
            Some(Audience::Matching) => "No participants are listed to send it to.",
        }
        .to_owned())
    } else if let Some(problem) = form.problem(&posted.written) {
        Err(problem.to_owned())
    } else {
        let refused = send(project_id, &posted.written, &recipients).await?;
        contacted.extend(recipients.iter().filter(|user| !refused.contains(user)));
        said(contacted.len(), refused.len())
    };

    let form = form.sent(posted.written, outcome);
    if !from_htmx(req) {
        return render(slug, project_id, user, posted.view, form).await;
    }

    let mut html = form.render_once()?;
    let now = Timestamp::now().to_string();
    for user in posted.shown.iter().filter(|user| contacted.contains(user)) {
        html.push_str(
            &ContactedCell {
                user: *user,
                contacted: Some(now.clone()),
                oob: true,
            }
            .render_once()?,
        );
    }
    Ok(Html(html).into_response())
}

/// What the tab says of a message once it's sent, as orrery's does.
const SENT: &str = "Your message has been sent.";

/// What the tab says of a message sent to `reached` participants and not to
/// another `refused`, who don't accept messages.
fn said(reached: usize, refused: usize) -> Result<String, String> {
    match (reached, refused) {
        (_, 0) => Ok(SENT.to_owned()),
        (0, 1) => Err(RECIPIENT_REFUSES.to_owned()),
        (0, _) => Err("None of them accept messages, so your message was not sent.".to_owned()),
        (_, 1) => Ok(format!(
            "{SENT} It did not go to 1 participant, who doesn't accept messages."
        )),
        (_, _) => Ok(format!(
            "{SENT} It did not go to {refused} participants, who don't accept messages."
        )),
    }
}

/// Sends `written` as project `project_id` to `recipients`, at once and as
/// one batch, in as many parts as they need. Gives those it wasn't sent to,
/// since they don't accept messages.
async fn send(
    project_id: Ulid,
    written: &Written,
    recipients: &[Ulid],
) -> Result<HashSet<Ulid>, Error> {
    let mut batch = None;
    let mut refused = HashSet::new();
    for part in recipients.chunks(SEND_PART) {
        let response: SendBulkResponse = request(
            "forum.messaging.send_bulk",
            SendBulkMessage {
                from_id: project_id,
                to_ids: part.to_vec(),
                subject: written.subject.clone(),
                body: written.body.clone(),
                pre_approved: true,
                batch,
            },
        )
        .await?;
        batch = Some(response.batch);
        refused.extend(response.refused);
    }
    Ok(refused)
}

/// When the project last wrote to someone; with `oob`, sent out of band to
/// bring the list's cell up to date.
#[derive(TemplateOnce)]
#[template(path = "pages/project_participants_contacted.stpl.html")]
struct ContactedCell {
    user: Ulid,

    /// RFC 3339.
    contacted: Option<String>,
    oob: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    #[test]
    fn the_sender_is_told_how_many_do_not_accept_messages() {
        check!(said(3, 0) == Ok(SENT.to_owned()));
        check!(said(0, 1) == Err(RECIPIENT_REFUSES.to_owned()));
        check!(said(0, 2).is_err());
        check!(
            said(3, 1)
                .unwrap()
                .ends_with("1 participant, who doesn't accept messages.")
        );
        check!(
            said(3, 2)
                .unwrap()
                .ends_with("2 participants, who don't accept messages.")
        );
    }

    #[test]
    fn someone_without_a_name_is_called_so_and_never_by_number() {
        check!(shown_name("Ada Lovelace") == "Ada Lovelace");
        check!(shown_name("") == NO_NAME);
        check!(shown_name("  ") == NO_NAME);
    }

    #[test]
    fn a_view_is_where_it_says_and_no_more() {
        check!(View::default().url("fern-watch") == "/projects/fern-watch/participants");
        let view = View {
            relation: Some(ParticipantKind::Saved),
            starred: Starred::Starred,
            q: " Ada L ".into(),
            sort: Some(SortBy::LastActive),
            order: Some(SortOrder::Ascending),
            page: Some(3),
        };
        check!(
            view.url("fern-watch")
                == "/projects/fern-watch/participants?relation=saved&starred=starred&q=Ada+L&sort=last-active&order=ascending&page=3"
        );
    }

    #[test]
    fn a_view_reads_back_from_its_address() {
        let view: View = serde_urlencoded::from_str(
            "relation=saved&starred=starred&q=Ada&sort=last-active&order=ascending&page=3",
        )
        .unwrap();
        check!(view.relation == Some(ParticipantKind::Saved));
        check!(view.sort == Some(SortBy::LastActive));
        check!(view.page() == 2);

        let blank: View = serde_urlencoded::from_str("relation=&starred=nonsense&sort=").unwrap();
        check!(blank == View::default());
    }

    #[test]
    fn sorting_again_by_the_same_reverses_it_from_the_start() {
        let view = View {
            page: Some(4),
            ..View::default()
        };
        let by_name = view.sorted_by(SortBy::Name);
        check!(by_name.order() == SortOrder::Ascending);
        check!(by_name.page() == 0);
        check!(by_name.sorted_by(SortBy::Name).order() == SortOrder::Descending);
        check!(view.sorted_by(SortBy::Since).order() == SortOrder::Ascending);
        check!(view.sorted_by(SortBy::Contributions).order() == SortOrder::Descending);
    }

    #[test]
    fn each_filter_applied_can_be_taken_off_alone() {
        let view = View {
            relation: Some(ParticipantKind::Joined),
            q: "ada".into(),
            page: Some(2),
            ..View::default()
        };
        let applied = view.applied();
        check!(applied.len() == 2);
        check!(applied[0].0 == "Joined");
        check!(applied[0].1.relation == None);
        check!(applied[0].1.q == "ada");
        check!(applied[0].1.page() == 0);
        check!(applied[1].1.relation == Some(ParticipantKind::Joined));
        check!(applied[1].1.q == "");
    }

    #[test]
    fn a_message_says_who_it_is_for_from_which_view_and_who_is_shown() {
        let ada = Ulid::from_parts(1, 1);
        let bea = Ulid::from_parts(2, 2);
        let posted = Posted::parse(
            format!(
                "subject=Hi&body=Thanks&audience=checked&to={ada}&to={bea}&to=x&shown={ada}&relation=saved&starred=unstarred&q=ada"
            )
            .as_bytes(),
        );
        check!(posted.written.subject == "Hi");
        check!(posted.audience == Some(Audience::Checked));
        check!(posted.checked == vec![ada, bea]);
        check!(posted.shown == vec![ada]);
        check!(posted.view.relation == Some(ParticipantKind::Saved));
        check!(posted.view.starred == Starred::Unstarred);
        check!(posted.view.q == "ada");
        check!(Posted::parse(b"relation=&audience=matching").view.relation == None);
    }

    #[test]
    fn consent_counts_only_after_the_statement_last_changed() {
        let changed = Some("2026-06-01T00:00:00Z".parse().unwrap());
        check!(consent_is_current(Some("2026-07-01T00:00:00Z"), changed));
        check!(!consent_is_current(Some("2026-05-01T00:00:00Z"), changed));
        check!(consent_is_current(Some("2026-05-01T00:00:00Z"), None));
        check!(!consent_is_current(None, None));
    }

    #[test]
    fn days_are_shown_as_orrery_shows_them() {
        check!(date("2026-11-16T15:15:03.171419Z") == "Nov 16, 2026");
        check!(date("not a time") == "not a time");
    }
}
