//! The form that adds a project (`/add/project`) and edits one
//! (`/projects/<slug>/edit`, among the project's editor pages), as orrery's
//! one project form does both (src/project/form.rs there): the same fields,
//! words and checks, judged against nothing for a new project and against
//! the project as saved for an edit ([`build::Original`]).
//!
//! A submission is read ([`values`]), checked ([`check`]) and built into
//! what to save ([`build`]), each field saved as the API's `project/add`
//! saves it ([`crate::project::record`]). It posts back to the form's own
//! address, which answers htmx with the form's shell alone and anything else
//! with the whole page: the shell with what stopped the submission; for an
//! edit saved, the form as saved, saying so; for a new project saved, a
//! redirect to its page. Each address has a `/check` beside it, which
//! answers what's wrong with the form as it stands, for the page's script to
//! show as the person goes (`js/detail-form.js`).

pub mod build;
pub mod check;
pub mod values;

use std::{collections::BTreeMap, sync::Arc};

use common::message::user::{BasicInfo, UserInfo};
use poem::{
    IntoResponse, Request, Response, handler,
    http::StatusCode,
    session::Session,
    web::{Html, Path, Query, Redirect},
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use self::{
    build::{Built, Managers, Original, Saved, build},
    check::topics_max,
    values::{FormValues, Investigator, List, Reference, Related, Resource, Text, TextKind},
};
use crate::{
    add::{AddQuery, TagInput, published_on_arrival, session_exchange},
    admin::autocomplete::{AutocompleteQuery, PublishFilter, search_projects},
    api::fields::{Fixed, FixedAnswers, Listing},
    audience::form::{AudienceAnswers, AudienceChoices},
    choice::{CheckboxOption, ChoiceCheckboxes, ChoiceLists, ChoiceValue},
    component::{
        Component, Head, StandardLayout,
        detail_page::{DetailPageKind, NEW_SUBMISSION_QUERY},
        floating_field::{CheckAnswer, FieldKind, FloatingField, FormError, FormErrors},
        image_field::{ImageField, ImageLayout, ImageUrlInput},
        location_picker::{PLACE_ANSWERS, PlaceFields, PlaceSearch, RegionEditor},
    },
    entity::{Entity, EntityKind},
    exchange::SubmissionExchange,
    middleware::{authorization::Authenticated, same_origin::SameOrigin},
    page_change::record_edit,
    peering::LoadStorePeered,
    project::{
        all::persist_new_project,
        editor_nav::{EditorHead, EditorPage, Gate, gate},
        field::{TIME_PER_PARTICIPATION, Vocabulary},
        field_source::FieldSource,
        investigator::ProjectInvestigator,
        reference::{ProjectReference, ReferenceType},
    },
    rewrite::{Described, RewriteOffer},
    schema::fields::{DONE_ANYWHERE, DONE_AT_AN_ADDRESS, DONE_IN_A_RANGE, PROJECT},
    submission::Submission,
};

/// The id of the description's field.
pub const DESCRIPTION_ID: &str = "project-description";

/// The help under the map of a project's area, which is also the problem
/// told when it's missing.
pub const AREA_HELP: &str = "Mark the area on the map, or find it by name.";

/// Where the form adds a project.
pub const ADD_PATH: &str = "/add/project";

/// Where the form for the project at `slug` is.
pub fn edit_path(slug: &str) -> String {
    format!("{}/edit", super::detail::path(slug))
}

/// Where the form at `action` is checked as it stands.
fn check_path(action: &str) -> String {
    format!("{action}/check")
}

/// Where the projects to relate one to are searched for.
pub const RELATED_SEARCH_PATH: &str = "/add/project/related";

/// What an edit that couldn't be saved says, as orrery's form says it.
const EDIT_NOT_SAVED: &str = "Your changes couldn't be saved. Try again in a moment.";

/// What a new project that couldn't be saved says.
const ADD_NOT_SAVED: &str = "Your project couldn't be saved. Try again in a moment.";

/// The label the schema page gives the field `key`, which the form gives it
/// too.
fn label(key: &str) -> &'static str {
    PROJECT
        .field(key)
        .and_then(|field| field.label)
        .unwrap_or_else(|| panic!("{key} is a labelled project field"))
}

/// The answers of `answers`, as a form offers them: each as it's submitted,
/// with what it means.
pub fn options(answers: FixedAnswers) -> Vec<(String, &'static str)> {
    answers
        .iter()
        .map(|(answer, means)| (answer.to_string(), *means))
        .collect()
}

/// The project a form edits, as its heading and links name it.
#[derive(Debug, Clone)]
pub struct Editing {
    pub project_id: Ulid,
    pub name: String,
    pub slug: String,
    /// The address of the account that owns it, which may always edit it;
    /// blank when it can't be found.
    pub owner: String,
}

/// The project's cover image, as the form asks for it.
fn cover_image(values: &FormValues, errors: &FormErrors) -> ImageField {
    ImageField {
        label: String::new(),
        value: values.image.clone(),
        credit: Some(values.text(values::Text::ImageCredit).to_string()),
        layout: ImageLayout::Cover,
        heading: Some(crate::add::words::image_label(Described::Project)),
        required: true,
        problem: errors.described_by(ImageUrlInput::NAME),
        errors: Some(errors.clone()),
        // A project's image is uploaded; orrery's project form offers no
        // link in its place.
        link: false,
        saved: None,
    }
}

/// The project's tags, as the form asks for them.
fn tag_input(values: &FormValues) -> TagInput {
    TagInput {
        value: values.tags.clone(),
        help: crate::add::words::tags_help(Described::Project),
    }
}

/// The checkboxes the form offers for `list`, which picks from the fixed
/// `vocabulary`, each submitted as its value's name: all but those it
/// records and doesn't ask ([`List::recorded_not_asked`]).
fn vocabulary_options(list: List, vocabulary: Vocabulary) -> Vec<CheckboxOption> {
    let mut options: Vec<CheckboxOption> = vocabulary
        .0
        .iter()
        .filter(|(id, _)| !list.recorded_not_asked().contains(id))
        .map(|&(_, name)| CheckboxOption {
            value: name.to_string(),
            label: name.to_string(),
        })
        .collect();
    list.order().arrange(&mut options, |option| &option.label);
    options
}

/// The form, with its heading and notices: what a submission swaps in place,
/// with htmx.
#[derive(TemplateOnce)]
#[template(path = "site/project_form.stpl.html")]
pub struct FormShell {
    /// The project edited, or `None` for a new one.
    editing: Option<Editing>,
    errors: FormErrors,
    values: FormValues,
    /// The exchange a new project is added through.
    exchange: Option<SubmissionExchange>,
    /// Whether that exchange publishes what this visitor adds as it arrives.
    publishes: bool,
    /// Each list's checkboxes.
    lists: BTreeMap<List, ChoiceCheckboxes>,
    tags: TagInput,
    image: ImageField,
    region: RegionEditor,
    /// The lists who the project is for is chosen from, and who it was
    /// saved for.
    audience: AudienceChoices,
    saved_audience: Option<AudienceAnswers>,
    /// Whether the last submission saved the edit, until the next change.
    just_saved: bool,
    /// Whether the form is a draft brought back, unsubmitted ([`add_draft`]).
    restored: bool,
    /// The offer to rewrite the description.
    rewrite: RewriteOffer,
    /// Where the form posts.
    action: String,
}

impl FormShell {
    /// The form showing `values`, refused over `errors`, for `original`:
    /// offering what an edit keeps of what it was saved picking.
    pub async fn new(
        original: &Original,
        mut values: FormValues,
        errors: FormErrors,
        user: Option<&BasicInfo>,
    ) -> Result<Self, anyhow::Error> {
        let mut lists = BTreeMap::new();
        for list in List::ALL {
            let options: Vec<CheckboxOption> = match list.listing() {
                Listing::Choice(choices) => ChoiceValue::offered(choices, &original.kept(*list))
                    .await?
                    .into_iter()
                    .map(CheckboxOption::from)
                    .collect(),
                Listing::Vocabulary(vocabulary) => vocabulary_options(*list, vocabulary),
                Listing::EventTypes => unreachable!("a project picks no event types"),
            };
            let (help, required): (std::borrow::Cow<'static, str>, bool) = match list {
                List::Topics => (check::topics_help().into(), true),
                List::Practices => (
                    "Which of these scientific practices will participants experience?".into(),
                    false,
                ),
                List::ParticipationTasks => ("What do you ask participants to do?".into(), false),
                List::Activities
                | List::DataAggregation
                | List::DataAccess
                | List::DataConsent
                | List::IntendedOutcomes
                | List::Sponsors
                | List::Stakeholders => ("Select all that apply.".into(), false),
            };
            let limit = (*list == List::Topics).then(topics_max).flatten();
            let checkboxes = ChoiceCheckboxes::of_options(
                list.name(),
                options,
                values.list(*list).iter().cloned().collect(),
                limit,
            )
            .with_legend(label(list.name()))
            .with_help(Some(help))
            .required(required)
            .errors(&errors);
            lists.insert(*list, checkboxes);
        }

        let image = cover_image(&values, &errors);
        let tags = tag_input(&values);
        let region = RegionEditor::new("regions", "project-regions", values.regions.clone())
            .described_by("project-regions-help")
            .errors(&errors);

        // An exchange is a new project's alone.
        let (exchange, publishes) = match original {
            Original::New => {
                let exchange = SubmissionExchange::find(&values.exchange).await?;
                if exchange.is_none() {
                    values.exchange.clear();
                }
                let publishes = published_on_arrival(exchange.as_ref(), user).await?;
                (exchange, publishes)
            }
            Original::Saved(_) => {
                values.exchange.clear();
                (None, false)
            }
        };

        let (editing, action) = match original.saved() {
            Some(saved) => (
                Some(Editing {
                    project_id: saved.project.project_id,
                    name: saved.project.name.clone(),
                    slug: saved.slug.clone(),
                    owner: saved.owner.clone(),
                }),
                edit_path(&saved.slug),
            ),
            None => (None, ADD_PATH.to_string()),
        };

        Ok(FormShell {
            editing,
            errors,
            values,
            exchange,
            publishes,
            lists,
            tags,
            image,
            region,
            audience: AudienceChoices::load().await?,
            saved_audience: original.saved().map(|saved| saved.values.audience.clone()),
            just_saved: false,
            restored: false,
            rewrite: RewriteOffer::new(Described::Project, DESCRIPTION_ID),
            action,
        })
    }

    /// The page's title.
    fn title(&self) -> String {
        match &self.editing {
            Some(editing) => format!("Edit {}", editing.name),
            None => "Add Your Project".to_string(),
        }
    }

    fn check_path(&self) -> String {
        check_path(&self.action)
    }

    /// The checkboxes of `list`, which the shell shows once.
    fn checklist(lists: &mut BTreeMap<List, ChoiceCheckboxes>, list: List) -> ChoiceCheckboxes {
        lists.remove(&list).expect("each list is shown once")
    }

    /// The months a project may have been completed in, as the form offers
    /// them: each one's number, as it's saved, and its name.
    fn months() -> impl Iterator<Item = (String, &'static str)> {
        crate::i18n::MONTHS
            .iter()
            .enumerate()
            .map(|(index, name)| ((index + 1).to_string(), *name))
    }

    /// The years a project may have been completed in, as the form offers
    /// them, latest first: this year back to the earliest the form takes,
    /// and `saved`, the year a project has, if it's another.
    fn completion_years(saved: &str) -> Vec<String> {
        let this_year = i64::from(jiff::Zoned::now().year());
        let mut years: Vec<i64> = (*check::COMPLETION_YEARS.start()..=this_year)
            .rev()
            .collect();
        if let Ok(saved) = saved.trim().parse::<i64>()
            && !years.contains(&saved)
        {
            years.push(saved);
            years.sort_unstable_by(|a, b| b.cmp(a));
        }
        years.into_iter().map(|year| year.to_string()).collect()
    }

    /// "Time per participation"'s values, as its select offers them.
    fn times() -> impl Iterator<Item = (String, &'static str)> {
        TIME_PER_PARTICIPATION
            .0
            .iter()
            .map(|(id, name)| (id.to_string(), *name))
    }

    /// Whether `answer` is the one `chosen`.
    fn is(chosen: Option<Fixed>, answer: &str) -> bool {
        chosen.is_some_and(|chosen| chosen.to_string() == answer)
    }

    /// The answers to "Where can people do this project?", in the event
    /// form's words, order and notes ([`PLACE_ANSWERS`]): each as the form
    /// submits it, its words and the note under them.
    fn place_answers() -> impl Iterator<Item = (String, &'static str, &'static str)> {
        let [at, area, anywhere] = PLACE_ANSWERS;
        [
            (DONE_AT_AN_ADDRESS, at),
            (DONE_IN_A_RANGE, area),
            (DONE_ANYWHERE, anywhere),
        ]
        .into_iter()
        .map(|(answer, (_, words, note))| (answer.to_string(), words, note))
    }

    /// The place search, for a project at one place, as the event form's.
    fn place_search(&self) -> PlaceSearch {
        let values = &self.values;
        let text = |text: Text| values.text(text).to_string();
        PlaceSearch::new(
            "Project location",
            PlaceFields {
                location_name: text(Text::LocationName),
                address: text(Text::Address),
                city: text(Text::City),
                state: text(Text::State),
                zip: text(Text::Zip),
                country: text(Text::Country),
                latitude: values.latitude.clone(),
                longitude: values.longitude.clone(),
                place_query: values.place_query.clone(),
            },
            &self.errors,
        )
    }
}

/// The page around the form.
#[derive(TemplateOnce)]
#[template(path = "site/project_form_page.stpl.html")]
struct FormPage {
    title: String,
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<FormContent> as Component>::Prepared,
}

/// The form on its page: for an edit, in the frame of the project's editor
/// pages.
#[derive(TemplateOnce)]
#[template(path = "site/project_form_content.stpl.html")]
pub struct FormContent {
    head: Option<EditorHead>,
    body: FormBody,
}

impl FormContent {
    async fn around(shell: FormShell) -> Self {
        let head = match &shell.editing {
            Some(editing) => Some(
                EditorHead::of(
                    &editing.slug,
                    editing.project_id,
                    EditorPage::Edit,
                    "Edit Project",
                    editing.name.clone(),
                )
                .await,
            ),
            None => None,
        };
        FormContent {
            head,
            body: FormBody { shell },
        }
    }
}

/// The form, then the rows its script copies when one is added, which a
/// submission's swap leaves in place.
#[derive(TemplateOnce)]
#[template(path = "site/project_form_body.stpl.html")]
pub struct FormBody {
    shell: FormShell,
}

/// The form in reply to a request: the shell alone to htmx, else the whole
/// page, at `path`.
async fn respond(
    req: &Request,
    shell: FormShell,
    path: String,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<Response, anyhow::Error> {
    if crate::htmx::from_htmx(req) {
        return Ok(Html(shell.render_once()?).into_response());
    }

    let title = shell.title();
    let layout = StandardLayout::new(path, FormContent::around(shell).await)
        .prepare(user_info)
        .await?;
    FormPage {
        title,
        head: Head::default().with_project_form().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

/// Send the visitor to `path`: with htmx, by telling it to; else by a
/// redirect.
fn go_to(req: &Request, path: &str) -> Response {
    if crate::htmx::from_htmx(req) {
        Response::builder().header("HX-Redirect", path).finish()
    } else {
        Redirect::see_other(path).into_response()
    }
}

/// The address of `user`'s account, which a new project's managers start
/// with; blank when it can't be found.
async fn email_of(user: Ulid) -> Result<String, anyhow::Error> {
    Ok(crate::admin::autocomplete::resolve_user_names(vec![user])
        .await?
        .into_iter()
        .next()
        .map(|(_, email)| email)
        .unwrap_or_default())
}

/// GET `/add/project` -- the (empty) form for a new project. Adding one
/// requires signing in, so a visitor who isn't is invited to, in its place.
#[handler]
#[tracing::instrument]
pub async fn add_page(
    Authenticated(user_info): Authenticated,
    session: &Session,
    Query(query): Query<AddQuery>,
    req: &Request,
) -> Result<Response, anyhow::Error> {
    let exchange = session_exchange(session, &query).await?;

    let Some(user) = user_info.as_deref() else {
        return crate::add::SignIn::new("Add Your Project", "a project", ADD_PATH, &query)
            .page(ADD_PATH)
            .await;
    };

    let mut values = FormValues::blank(
        exchange
            .map(|exchange| exchange.path_id.to_string())
            .unwrap_or_default(),
    );
    values.managers = email_of(user.user_id).await?;
    let shell = FormShell::new(&Original::New, values, FormErrors::new(), Some(user)).await?;
    respond(req, shell, ADD_PATH.to_string(), user_info).await
}

/// POST `/add/project/draft` -- a draft of a new project brought back, as
/// the form's script kept it in the tab (js/detail-form.js), so that what
/// was entered survives leaving the page and signing in again: the form
/// filled in with it, its problems not yet shown. Someone signed out is sent
/// to the form, which invites them to sign in.
#[handler]
#[tracing::instrument(skip(body))]
pub async fn add_draft(
    _: SameOrigin,
    Authenticated(user_info): Authenticated,
    req: &Request,
    body: String,
) -> poem::Result<Response> {
    let Some(user) = user_info.clone() else {
        return Ok(go_to(req, ADD_PATH));
    };
    let values = FormValues::submitted(&body)?;
    let mut shell = FormShell::new(&Original::New, values, FormErrors::new(), Some(&user)).await?;
    shell.restored = true;
    Ok(respond(req, shell, ADD_PATH.to_string(), user_info).await?)
}

/// POST `/add/project` -- check and save a new project, and go to its page,
/// which thanks the person for a project waiting for review; or the form
/// back, as submitted, with what stopped it.
#[handler]
#[tracing::instrument(skip(body))]
pub async fn add_submit(
    Authenticated(user_info): Authenticated,
    req: &Request,
    body: String,
) -> poem::Result<Response> {
    let Some(user) = user_info.clone() else {
        // Signed out since the form was shown: the form sends them to sign in.
        return Ok(go_to(req, ADD_PATH));
    };
    let original = Original::New;
    let values = FormValues::submitted(&body)?;
    let managers = Managers::resolve(&values, &original).await?;
    let lists = ChoiceLists::load().await?;

    let built = match build(
        &values,
        &original,
        &managers,
        &lists,
        user.user_id,
        user.is_staff(),
    )
    .await
    {
        Ok(built) => built,
        Err(errors) => {
            let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
            return Ok(respond(req, shell, ADD_PATH.to_string(), user_info).await?);
        }
    };

    let (project_id, slug) = match add(built.project.clone(), &values, &user).await {
        Ok(added) => added,
        Err(err) => {
            tracing::error!(?err, "Adding a project failed");
            let errors = FormErrors::from(FormError::general(ADD_NOT_SAVED));
            let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
            return Ok(respond(req, shell, ADD_PATH.to_string(), user_info).await?);
        }
    };

    // The project is added; what it has besides is saved now it has an id.
    // If that fails, the form edits the project it added, with what didn't
    // save still in it, to save again.
    let failures = save_related(project_id, &built).await;
    let published = Entity::of_kind(&slug, EntityKind::Project).await?.publish();
    if failures.is_empty() {
        let path = super::detail::path(&slug);
        return Ok(go_to(
            req,
            &if published {
                path
            } else {
                format!("{path}?{NEW_SUBMISSION_QUERY}")
            },
        ));
    }
    let saved = Saved::load(project_id, slug.clone(), published, user.is_staff()).await?;
    let original = Original::Saved(Box::new(saved));
    let errors = FormErrors::from(FormError::general(format!(
        "Your project was added. {}",
        failures.join(" ")
    )));
    let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
    let path = edit_path(&slug);
    let mut response = respond(req, shell, path.clone(), user_info).await?;
    // The address is the edit form's from now on.
    if crate::htmx::from_htmx(req)
        && let Ok(path) = path.parse()
    {
        response.headers_mut().insert("HX-Replace-Url", path);
    }
    Ok(response)
}

/// Save the new `project`, checked and built from `values`, as `user` adds
/// it, through the exchange the form names: its id, and its page's slug.
async fn add(
    mut project: crate::project::all::ProjectAll,
    values: &FormValues,
    user: &BasicInfo,
) -> Result<(Ulid, String), anyhow::Error> {
    // Everything the project's own person wrote stands against imports, as
    // orrery gives a project made through its form full authority.
    project.update_source = Some(FieldSource::of_editor(user.is_staff()));

    // Submitted through an exchange, it waits in that exchange's approval
    // queue (`reviewed` starts false), unless the exchange publishes it as it
    // arrives.
    let exchange = SubmissionExchange::find(&values.exchange).await?;
    let published = published_on_arrival(exchange.as_ref(), Some(user)).await?;

    let project_id = project.project_id;
    let editors = project.page_editor_ids.to_vec();
    let slug = persist_new_project(
        project,
        published,
        user.user_id,
        Submission::Submitted,
        exchange.as_ref(),
    )
    .await?;
    if let Err(err) = crate::page_manager::after_project_added(Some(user.user_id), &editors).await {
        tracing::warn!(%project_id, ?err, "Could not update a new project's managers' status");
    }
    Ok((project_id, slug))
}

/// Save the publications and investigators `built` has, through their own
/// saves: what to tell the person of any that failed.
async fn save_related(project_id: Ulid, built: &Built) -> Vec<String> {
    let mut failures = Vec::new();
    if let Some(references) = &built.references
        && let Err(err) = ProjectReference::replace_for(project_id, references.clone()).await
    {
        tracing::error!(%project_id, ?err, "Saving a project's publications failed");
        failures.push("Its publications couldn't be saved. Try again in a moment.");
    }
    if let Some(investigators) = &built.investigators
        && let Err(err) = ProjectInvestigator::replace_for(project_id, investigators.clone()).await
    {
        tracing::error!(%project_id, ?err, "Saving a project's investigators failed");
        failures.push("Its principal investigators couldn't be saved. Try again in a moment.");
    }
    failures.into_iter().map(str::to_string).collect()
}

/// The project whose page is at `slug`, as saved, for `user` to edit; or
/// what to answer instead: sign in, for a visitor who isn't signed in, and
/// not found for anyone who may not edit it.
async fn editable(
    slug: &str,
    user_info: Option<Arc<BasicInfo>>,
) -> Result<Result<(Arc<BasicInfo>, Saved), Response>, anyhow::Error> {
    let (user, project_id) = match gate(slug, &edit_path(slug), user_info).await? {
        Gate::Open {
            user,
            target: project_id,
        } => (user, project_id),
        Gate::Closed(response) => return Ok(Err(response)),
    };
    let entity = Entity::of_kind(slug, EntityKind::Project).await?;
    let saved = Saved::load(
        project_id,
        entity.slug().to_string(),
        entity.publish(),
        user.is_staff(),
    )
    .await?;
    Ok(Ok((user, saved)))
}

/// GET `/projects/:slug/edit` -- the form for the project, filled in as
/// saved, for those who may edit it.
#[handler]
#[tracing::instrument]
pub async fn edit_page(
    Authenticated(user_info): Authenticated,
    Path(slug): Path<String>,
    req: &Request,
) -> Result<Response, anyhow::Error> {
    let (user, saved) = match editable(&slug, user_info.clone()).await? {
        Ok(editable) => editable,
        Err(response) => return Ok(response),
    };
    let values = saved.values.clone();
    let original = Original::Saved(Box::new(saved));
    let shell = FormShell::new(&original, values, FormErrors::new(), Some(&user)).await?;
    respond(req, shell, edit_path(&slug), user_info).await
}

/// POST `/projects/:slug/edit` -- check and save an edit, and show the form
/// as saved, saying so; or the form as submitted, with what stopped it.
#[handler]
#[tracing::instrument(skip(body))]
pub async fn edit_submit(
    Authenticated(user_info): Authenticated,
    Path(slug): Path<String>,
    req: &Request,
    body: String,
) -> poem::Result<Response> {
    let (user, saved) = match editable(&slug, user_info.clone()).await? {
        Ok(editable) => editable,
        Err(response) => return Ok(response),
    };
    let path = edit_path(&saved.slug);
    let original = Original::Saved(Box::new(saved));
    let values = FormValues::submitted(&body)?;
    let managers = Managers::resolve(&values, &original).await?;
    let lists = ChoiceLists::load().await?;

    let built = match build(
        &values,
        &original,
        &managers,
        &lists,
        user.user_id,
        user.is_staff(),
    )
    .await
    {
        Ok(built) => built,
        Err(errors) => {
            let shell = FormShell::new(&original, values, errors, Some(&user)).await?;
            return Ok(respond(req, shell, path, user_info).await?);
        }
    };

    let saved = original.saved().expect("an edit is of a saved project");
    let failures = match save(saved, &built, &user).await {
        Ok(()) => save_related(saved.project.project_id, &built).await,
        Err(err) => {
            tracing::error!(%slug, ?err, "Saving a project's edit failed");
            vec![EDIT_NOT_SAVED.to_string()]
        }
    };

    let shell = if failures.is_empty() {
        // As saved, which the save may have tidied (an address placed, say).
        let (_, saved) = match editable(&slug, Some(user.clone())).await? {
            Ok(editable) => editable,
            Err(response) => return Ok(response),
        };
        let values = saved.values.clone();
        let original = Original::Saved(Box::new(saved));
        let mut shell = FormShell::new(&original, values, FormErrors::new(), Some(&user)).await?;
        shell.just_saved = true;
        shell
    } else {
        let errors = FormErrors::from(FormError::general(failures.join(" ")));
        FormShell::new(&original, values, errors, Some(&user)).await?
    };
    Ok(respond(req, shell, path, user_info).await?)
}

/// Save `built`, an edit of `saved` that passed its checks, as `editor` made
/// it: the project, when the edit changes it, recording as the editor's only
/// the fields it changed.
pub async fn save(saved: &Saved, built: &Built, editor: &BasicInfo) -> Result<(), anyhow::Error> {
    if !built.changes_project() {
        return Ok(());
    }
    let is_staff = editor.is_staff();
    let source = FieldSource::of_editor(is_staff);
    let mut project = built.project.clone();
    let project_id = project.project_id;
    project.update_source = Some(source);
    project.keep_sources_except(&built.changed_fields()).await?;
    project.store().await?;

    if built.moves_address()
        && let Err(err) = crate::geocode::repin_project(project_id, Some(source)).await
    {
        tracing::warn!(%project_id, ?err, "Placing an edited project failed");
    }
    if built.changed.contains("managers") {
        let mut affected: Vec<Ulid> = saved.project.page_editor_ids.to_vec();
        affected.extend(project.page_editor_ids.iter().copied());
        affected.sort();
        affected.dedup();
        if let Err(err) = crate::page_manager::trigger_page_editor_sync_for_users(&affected).await {
            tracing::warn!(%project_id, ?err, "Could not update a project's managers' status");
        }
    }
    if let Err(err) = common::service::log_activity(
        None,
        record_edit(DetailPageKind::Project, is_staff),
        editor.user_id,
        project_id,
        "form".to_string(),
    )
    .await
    {
        tracing::warn!(%project_id, ?err, "Could not record a project's edit");
    }
    Ok(())
}

/// What's wrong with `values` as it stands, for the page's script
/// ([`CheckAnswer`]).
async fn check_reply(values: &FormValues, original: &Original) -> Result<Response, anyhow::Error> {
    let managers = Managers::resolve(values, original).await?;
    let audience = AudienceChoices::load().await?;
    let errors = check::check(values, original, &managers, &audience);
    Ok(Html(CheckAnswer::new(&errors).render_once()?).into_response())
}

/// POST `/add/project/check` -- what's wrong with a new project's form as it
/// stands ([`check_reply`]). Only for those signed in, who are the only
/// ones the form is shown to: it says whether an address is an account's.
#[handler]
#[tracing::instrument(skip(body))]
pub async fn add_check(
    Authenticated(user_info): Authenticated,
    body: String,
) -> poem::Result<Response> {
    if user_info.is_none() {
        return Err(poem::Error::from_status(StatusCode::NOT_FOUND));
    }
    let values = FormValues::submitted(&body)?;
    Ok(check_reply(&values, &Original::New).await?)
}

/// POST `/projects/:slug/edit/check` -- what's wrong with an edit's form as
/// it stands, judged against the project as saved ([`check_reply`]).
#[handler]
#[tracing::instrument(skip(body))]
pub async fn edit_check(
    Authenticated(user_info): Authenticated,
    Path(slug): Path<String>,
    body: String,
) -> poem::Result<Response> {
    let (_, saved) = match editable(&slug, user_info).await? {
        Ok(editable) => editable,
        Err(response) => return Ok(response),
    };
    let original = Original::Saved(Box::new(saved));
    let values = FormValues::submitted(&body)?;
    Ok(check_reply(&values, &original).await?)
}

/// The related-project pickers, by the field their picks are submitted as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelatedList {
    PartOf,
    AssociatedProjects,
}

impl RelatedList {
    const ALL: [RelatedList; 2] = [RelatedList::PartOf, RelatedList::AssociatedProjects];

    /// The picker named `name`.
    fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|list| list.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            RelatedList::PartOf => "part_of",
            RelatedList::AssociatedProjects => "associated_projects",
        }
    }

    /// The id of the list of what its search found, whose options are
    /// numbered after it.
    pub fn results_id(self) -> String {
        format!("{}-results", self.name())
    }

    /// The id of what says aloud how many its search found.
    pub fn status_id(self) -> String {
        format!("{}-status", self.name())
    }
}

/// What the related-project search is asked: the words typed, which picker
/// asks, the project being edited, which isn't offered as related to itself,
/// and those already picked, which aren't offered again (each picked one's
/// `[id]`, as the picker submits it).
#[derive(Debug)]
pub struct RelatedQuery {
    q: String,
    picker: Option<RelatedList>,
    not: Vec<String>,
}

impl RelatedQuery {
    fn of(pairs: Vec<(String, String)>) -> Self {
        let mut query = RelatedQuery {
            q: String::new(),
            picker: None,
            not: Vec::new(),
        };
        for (key, value) in pairs {
            match key.as_str() {
                "q" => query.q = value,
                "picker" => query.picker = RelatedList::named(&value),
                "not" => query.not.push(value),
                key if key.ends_with("[id]") => query.not.push(value),
                _ => {}
            }
        }
        query
    }

    /// Whether `id` may be offered.
    fn offers(&self, id: &str) -> bool {
        !self.not.iter().any(|not| not.trim() == id)
    }
}

/// One project the related-project search found.
pub struct Found {
    pub id: String,
    pub name: String,
}

/// The projects found, as the picker's options, and, out of band, how many,
/// said aloud.
#[derive(TemplateOnce)]
#[template(path = "site/project_related_results.stpl.html")]
struct RelatedResults {
    picker: RelatedList,
    found: Vec<Found>,
}

/// GET `/add/project/related?q=` -- the published projects whose names hold
/// the words typed, to relate a project to: the related-project picker's
/// options. Only for those signed in, who are the only ones the form is
/// shown to.
#[handler]
#[tracing::instrument]
pub async fn related_search(
    Authenticated(user_info): Authenticated,
    Query(pairs): Query<Vec<(String, String)>>,
) -> poem::Result<Response> {
    if user_info.is_none() {
        return Err(poem::Error::from_status(StatusCode::NOT_FOUND));
    }
    let query = RelatedQuery::of(pairs);
    let q = query.q.trim();
    let Some(picker) = query.picker else {
        return Err(poem::Error::from_status(StatusCode::BAD_REQUEST));
    };
    if q.is_empty() {
        return Ok(Html(String::new()).into_response());
    }
    let search = AutocompleteQuery {
        search: Some(q.to_string()),
        publish: Some(PublishFilter::Published),
        field_name: None,
        kind: None,
    };
    let found = search_projects(&search)
        .await?
        .into_iter()
        .map(|result| Found {
            id: result.id.to_string(),
            name: result.name,
        })
        .filter(|found| query.offers(&found.id))
        .collect();
    Ok(Html(
        RelatedResults { picker, found }
            .render_once()
            .map_err(anyhow::Error::from)?,
    )
    .into_response())
}

/// The form's value for the text `text`, as a field of its kind, with its
/// problem marked.
pub fn text_field(
    values: &FormValues,
    errors: &FormErrors,
    text: Text,
    label: &'static str,
) -> FloatingField {
    let kind = match text.kind() {
        TextKind::Line => FieldKind::Text,
        TextKind::Long => FieldKind::TextArea { rows: 4 },
        TextKind::Url => FieldKind::Url,
        TextKind::Email => FieldKind::Email,
    };
    FloatingField::new(kind, text.name(), label, values.text(text)).errors(errors)
}

/// Related projects: those picked, over the search that adds them.
#[derive(TemplateOnce)]
#[template(path = "site/project_related_picker.stpl.html")]
pub struct RelatedPicker<'a> {
    /// The field they're submitted as.
    pub list: RelatedList,
    pub label: &'static str,
    pub help: &'static str,
    pub picked: Vec<&'a Related>,
    /// Whether only one may be picked, which a new pick replaces.
    pub single: bool,
    /// The id of the project being edited, which isn't offered; blank for a
    /// new one.
    pub not: &'a str,
}

/// One related project picked, submitted under `prefix`: blank in the
/// template the form's script copies.
#[derive(TemplateOnce)]
#[template(path = "site/project_related_item.stpl.html")]
pub struct RelatedItem<'a> {
    pub prefix: String,
    pub id: &'a str,
    pub name: &'a str,
}

/// One publication's row.
#[derive(TemplateOnce)]
#[template(path = "site/project_reference_row.stpl.html")]
pub struct ReferenceRow<'a> {
    pub row: &'a Reference,
    pub errors: &'a FormErrors,
}

/// One principal investigator's row.
#[derive(TemplateOnce)]
#[template(path = "site/project_investigator_row.stpl.html")]
pub struct InvestigatorRow<'a> {
    pub row: &'a Investigator,
    pub errors: &'a FormErrors,
}

/// One resource's row.
#[derive(TemplateOnce)]
#[template(path = "site/project_resource_row.stpl.html")]
pub struct ResourceRow<'a> {
    pub row: &'a Resource,
    pub errors: &'a FormErrors,
}

/// The rows the form's script copies when one is added, beside the form's
/// shell so that a submission's swap leaves them.
#[derive(TemplateOnce)]
#[template(path = "site/project_form_rows.stpl.html")]
pub struct RowTemplates;

/// The kinds of publication, as the form's select offers them: each by
/// orrery's number for it.
pub fn reference_types() -> impl Iterator<Item = (i64, ReferenceType)> {
    ReferenceType::ALL
        .into_iter()
        .map(|kind| (kind.orrery_code(), kind))
}

#[cfg(test)]
mod tests;
