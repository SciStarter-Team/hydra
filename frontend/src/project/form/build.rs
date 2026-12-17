//! What a valid project form saves ([`build`]), and the saved project an
//! edit is judged against ([`Original`]).
//!
//! The form's values are turned into the record the API's `project/add`
//! takes ([`record`]): each field under its key, as the schema page
//! describes it. Each field the submission changes is then read by its kind
//! and saved on the project as the API saves it ([`crate::project::record`]),
//! so a field means the same however it arrives. An edit saves only what it
//! changed, compared with the project as saved, and records only those
//! fields as the editor's: a change made elsewhere to anything else, by staff
//! or by an import, isn't taken as theirs.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::Error;
use common::{shared::db, timestring::TimeString};
use serde_json::{Map, Value, json};
use ulid::Ulid;

use super::{
    check::{amount, check, whole},
    values::{Flag, FormValues, List, Text},
};
use crate::project::where_and_how::{self, Country, Outside, Said, Way, When};
use crate::{
    api::fields::{Fixed, Notes},
    audience::{AgeBands, form::AudienceChoices},
    choice::ChoiceLists,
    component::floating_field::{FormError, FormErrors},
    contact::FlatContacts,
    event::location::{SavedAddress, pinned_point},
    peering::LoadStorePeered,
    project::{
        ProjectStatus,
        all::ProjectAll,
        field::ProjectFieldType,
        investigator::ProjectInvestigator,
        record::{self, apply, is_contact},
        reference::ProjectReference,
    },
    rewrite::Described,
    schema::fields::{DONE_AT_AN_ADDRESS, PROJECT},
};

/// What the form's project was saved as: nothing, for a new project.
#[derive(Debug, Clone)]
pub enum Original {
    New,
    Saved(Box<Saved>),
}

/// How a project being edited was saved.
#[derive(Debug, Clone)]
pub struct Saved {
    pub project: ProjectAll,
    pub slug: String,
    /// Whether its page is published.
    pub published: bool,
    pub references: Vec<ProjectReference>,
    pub investigators: Vec<ProjectInvestigator>,
    /// The addresses of the accounts that manage its page, in its order.
    pub manager_emails: Vec<String>,
    /// The address of the account that owns it, which may always edit it;
    /// blank when it can't be found.
    pub owner: String,
    /// The names of the projects it's related to, by id.
    pub related_names: HashMap<Ulid, String>,
    /// The address it's saved at, and where it's pinned.
    pub address: SavedAddress,
    /// The form as it's filled in from all this, which a submission is
    /// compared with.
    pub values: FormValues,
}

impl Saved {
    /// The project `project_id`, whose page at `slug` is `published` or not,
    /// as someone, staff or not (`is_staff`), edits it.
    pub async fn load(
        project_id: Ulid,
        slug: String,
        published: bool,
        is_staff: bool,
    ) -> Result<Saved, Error> {
        let project = ProjectAll::load(project_id).await?;
        let references = ProjectReference::get_for_entity(project_id).await?;
        let investigators = ProjectInvestigator::get_for_entity(project_id).await?;

        let mut accounts: Vec<Ulid> = project.page_editor_ids.to_vec();
        if project.page_creator_id != Ulid::nil() {
            accounts.push(project.page_creator_id);
        }
        let emails: HashMap<Ulid, String> =
            crate::admin::autocomplete::resolve_user_names(accounts)
                .await?
                .into_iter()
                .collect();
        let manager_emails = project
            .page_editor_ids
            .iter()
            .filter_map(|id| emails.get(id).cloned())
            .collect();
        let owner = emails
            .get(&project.page_creator_id)
            .cloned()
            .unwrap_or_default();

        let related: Vec<Ulid> = project
            .part_of
            .iter()
            .chain(project.associated_projects.iter())
            .copied()
            .collect();
        let related_names = crate::add::related::names(&related).await?;

        let mut saved = Saved {
            project,
            slug,
            published,
            references,
            investigators,
            manager_emails,
            owner,
            related_names,
            address: SavedAddress::of_project(&project_id.to_string()).await?,
            values: FormValues::default(),
        };
        saved.values = FormValues::of_saved(&saved, is_staff, &AgeBands::load().await?);
        Ok(saved)
    }
}

impl Original {
    pub fn saved(&self) -> Option<&Saved> {
        match self {
            Original::New => None,
            Original::Saved(saved) => Some(saved),
        }
    }

    pub fn editing(&self) -> bool {
        self.saved().is_some()
    }

    /// Whether what `of` reads from the form differs from what it read when
    /// the project was loaded, and so has to pass the checks a new
    /// project's does. Everything in a new project's form is new.
    pub fn changed<T: PartialEq + ?Sized>(
        &self,
        values: &FormValues,
        of: impl Fn(&FormValues) -> &T,
    ) -> bool {
        match self.saved() {
            None => true,
            Some(saved) => of(&saved.values) != of(values),
        }
    }

    /// What `list` was saved picking, which the form goes on offering when
    /// the list no longer does.
    pub fn kept(&self, list: List) -> BTreeSet<String> {
        self.saved()
            .map(|saved| saved.values.list(list).iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// The accounts the managers field names, read only when it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Managers {
    /// As saved: not read.
    Unchanged,
    /// The accounts, each named once, in the order typed.
    Found(Vec<Ulid>),
    /// What the field is refused over: an address no account has.
    Refused(String),
}

impl Managers {
    /// The accounts `values` names as managers, read as the API reads them,
    /// when the field changed from `original`.
    pub async fn resolve(values: &FormValues, original: &Original) -> Result<Managers, Error> {
        if !original.changed(values, |v| &v.managers) {
            return Ok(Managers::Unchanged);
        }
        let typed = Value::String(values.managers.clone());
        Ok(match record::resolve_accounts("managers", &typed).await? {
            Ok(accounts) => Managers::Found(accounts),
            Err(refused) => Managers::Refused(refused.message),
        })
    }
}

/// The record the API's `project/add` takes for what the form says of the
/// fields saved through [`apply`]: each under its key, as the schema page
/// describes it. A difficulty or a place never answered is left out, as
/// a record that says nothing of them. What only some answers ask is
/// empty under the others: whether people will be outside, the months in
/// season, and the countries.
pub fn record(values: &FormValues) -> Map<String, Value> {
    let mut fields = Map::new();
    let mut set = |key: &str, value: Value| {
        fields.insert(key.to_owned(), value);
    };

    for text in Text::ALL {
        set(text.name(), json!(values.text(*text).trim()));
    }
    for flag in Flag::ALL {
        set(flag.name(), json!(values.flag(*flag)));
    }
    for way in Way::ALL {
        set(way.key(), json!(values.ways.contains(&way)));
    }
    let key = |key: Option<&'static str>| key.map_or(Value::Null, |key| json!(key));
    set(
        "take_part_outside",
        key(values
            .outside
            .filter(|_| values.asks_outside())
            .map(Outside::key)),
    );
    set("take_part_when", key(values.when.map(When::key)));
    set(
        "take_part_months",
        json!(match values.when {
            Some(When::Season) => values.months.numbers().collect(),
            _ => Vec::<u8>::new(),
        }),
    );
    set(
        "countries",
        json!(match values.in_countries {
            true => values.countries.as_slice(),
            false => &[],
        }),
    );
    for list in List::ALL {
        set(list.name(), json!(values.list(*list)));
    }
    if let Some(answer) = values.contact_is_manager {
        set("contact_is_manager", json!(answer));
    }
    let answer = |answer: Option<Fixed>| match answer {
        Some(Fixed::Code(code)) => json!(code),
        Some(Fixed::Word(word)) => json!(word),
        None => Value::Null,
    };
    if values.difficulty.is_some() {
        set("difficulty", answer(values.difficulty));
    }
    if values.location_type.is_some() {
        set("location_type", answer(values.location_type));
    }
    set("promotion_time", answer(values.promotion_time));
    set(
        "time_per_participation",
        json!(values.time_per_participation.trim()),
    );
    set("end", json!(values.end.trim()));
    set("promotion_target", json!(values.promotion_target.trim()));
    set(
        "total_expense",
        json!(amount(&values.total_expense).ok().flatten()),
    );
    set(
        "month_completed",
        json!(whole(&values.month_completed).ok().flatten()),
    );
    set(
        "year_completed",
        json!(whole(&values.year_completed).ok().flatten()),
    );
    set(
        "part_of",
        json!(values.part_of.as_ref().map(|related| &related.id)),
    );
    set(
        "associated_projects",
        json!(
            values
                .associated_projects
                .iter()
                .map(|related| &related.id)
                .collect::<Vec<_>>()
        ),
    );
    set(
        "participant_files",
        json!(
            values
                .resources
                .iter()
                .filter(|row| !row.is_blank())
                .map(|row| [row.name.trim(), row.url.trim()])
                .collect::<Vec<_>>()
        ),
    );

    fields
}

/// The publications, as [`record::references`] reads them: those with
/// anything entered.
fn references_of(values: &FormValues) -> Value {
    json!(
        values
            .references
            .iter()
            .filter(|row| !row.is_blank())
            .map(|row| json!({
                "type": row.kind.map(|kind| kind.orrery_code()).unwrap_or(0),
                "label": row.label.trim(),
                "url": row.url.trim(),
                "citation": row.citation.trim(),
                "detailed_citation": row.detailed_citation.trim(),
            }))
            .collect::<Vec<_>>()
    )
}

/// The investigators, as [`record::investigators`] reads them.
fn investigators_of(values: &FormValues) -> Value {
    json!(
        values
            .investigators
            .iter()
            .filter(|row| !row.is_blank())
            .map(|row| json!({"name": row.name.trim(), "affiliation": row.affiliation.trim()}))
            .collect::<Vec<_>>()
    )
}

/// The tags `typed`, as they're stored, to compare.
fn tag_set(typed: &str) -> BTreeSet<String> {
    crate::tag::split(typed)
        .map(common::message::user::normalize_tag)
        .filter(|tag| !tag.is_empty())
        .collect()
}

/// The project field a key of the form is saved as, for recording where it
/// came from; `None` for one whose source isn't recorded.
pub fn field_type_of(key: &str) -> Option<ProjectFieldType> {
    if is_contact(key) {
        Some(ProjectFieldType::Contacts)
    } else if key == "managers" {
        Some(ProjectFieldType::PageEditorIds)
    } else {
        ProjectFieldType::from_name(key)
    }
}

/// What a valid form saves.
#[derive(Debug, Clone)]
pub struct Built {
    /// The project, with every change made.
    pub project: ProjectAll,
    /// The keys of what it changes, as the form names them.
    pub changed: BTreeSet<String>,
    /// The publications, when they're to be saved.
    pub references: Option<Vec<ProjectReference>>,
    /// The investigators, when they're to be saved.
    pub investigators: Option<Vec<ProjectInvestigator>>,
}

impl Built {
    /// Whether the project itself changes, rather than only its
    /// publications or investigators, which are saved apart.
    pub fn changes_project(&self) -> bool {
        !self.changed.is_empty()
    }

    /// The project fields it changes, for recording where they came from.
    pub fn changed_fields(&self) -> HashSet<ProjectFieldType> {
        self.changed
            .iter()
            .filter_map(|key| field_type_of(key))
            .collect()
    }

    /// Whether it moves the project's address without pinning it at a
    /// place picked, so that the address is looked up to place it anew.
    pub fn moves_address(&self) -> bool {
        !self.changed.contains("point")
            && self.changed.iter().any(|key| {
                matches!(
                    key.as_str(),
                    "address" | "city" | "state" | "zip" | "country" | "location_type"
                )
            })
    }
}

/// A new project, as one added through the form starts.
fn new_project(user_id: Ulid) -> ProjectAll {
    ProjectAll {
        project_id: Ulid::new(),
        created: TimeString::now(),
        page_creator_id: user_id,
        origin: "scistarter".to_string(),
        authoritative: true,
        ..ProjectAll::default()
    }
}

/// Check `values` against `original` and build what it saves, or say
/// everything there is to fix. `managers` is what the managers field names
/// ([`Managers::resolve`]), `lists` the lists the form picks from, and
/// `user` whoever submitted it, staff or not (`is_staff`): staff set staff's
/// own tags, and anyone else keeps those saved. `countries` are the codes
/// it names no country by ([`Country::unknown`]). It fails only when what
/// the save works out can't be read.
pub async fn build(
    values: &FormValues,
    original: &Original,
    managers: &Managers,
    lists: &ChoiceLists,
    user: Ulid,
    is_staff: bool,
) -> Result<Result<Built, FormErrors>, Error> {
    let audience = AudienceChoices::of(lists);
    let unknown = Country::unknown(&values.countries).await?;
    let mut errors = check(values, original, managers, &audience, &unknown);
    if !errors.is_empty() {
        return Ok(Err(errors));
    }

    let mut project = match original.saved() {
        Some(saved) => saved.project.clone(),
        None => new_project(user),
    };
    // How it stood before, which what the save changes of where, when and
    // how is judged by.
    let at_home = where_and_how::at_home_slug(lists);
    let before = match original.saved() {
        Some(saved) => Said::of(&saved.project, at_home),
        None => Said::default(),
    };
    let mut changed = BTreeSet::new();

    // The fields saved as the API saves them: for an edit, those changed.
    let now = record(values);
    let was = original.saved().map(|saved| record(&saved.values));
    let mut contacts = FlatContacts::of(&project.contacts);
    let mut notes = Notes::default();
    for (key, value) in &now {
        if was.as_ref().is_some_and(|was| was.get(key) == Some(value)) {
            continue;
        }
        let field = PROJECT
            .field(key)
            .unwrap_or_else(|| panic!("{key} is a project field"));
        match field.kind.read(key, value, lists, &mut notes).await {
            Ok(Some(read)) => {
                let applied = apply(&mut project, &mut contacts, key, read);
                debug_assert!(applied, "{key} is applied");
                changed.insert(key.clone());
            }
            // A value its list no longer holds: left as it was.
            Ok(None) => {}
            Err(refused) => errors.push(FormError::at(key.as_str(), refused.message)),
        }
    }
    if changed.iter().any(|key| is_contact(key)) {
        project.contacts = contacts.to_contacts(&project.contacts);
    }

    // Who it's for, asked as a whole ([`crate::audience::form`]): each part
    // that changes is a change of its own field.
    let kept = original
        .saved()
        .map(|saved| saved.project.saved_audience())
        .unwrap_or_default();
    let now = values.audience.saves(Described::Project, &audience, &kept);
    let was = project.saved_audience();
    for (key, differs) in [
        ("specific_audience", now.specific != was.specific),
        ("audience_groups", now.groups != was.groups),
        ("audience", now.ages != was.ages),
        ("limited_to", now.details != was.details),
    ] {
        if differs {
            changed.insert(key.to_string());
        }
    }
    project.set_audience(now);

    // The fields read in ways of their own.
    let mut changed_by = |key: &str, of: &dyn Fn(&FormValues) -> bool| {
        let differs = original.saved().is_none_or(|saved| of(&saved.values));
        if differs {
            changed.insert(key.to_string());
        }
        differs
    };
    if changed_by("name", &|was| was.name.trim() != values.name.trim()) {
        project.name = values.name.trim().to_string();
    }
    if changed_by("image", &|was| was.image != values.image) {
        project.image = values.image.trim().to_string();
    }
    if changed_by("tags", &|was| tag_set(&was.tags) != tag_set(&values.tags)) {
        let stored: Vec<String> = project.tags.iter().map(|tag| tag.to_string()).collect();
        project.tags = crate::tag::as_set_by(
            crate::tag::split(&values.tags),
            stored.iter().map(String::as_str),
            is_staff,
        );
    }
    if changed_by("status", &|was| was.status != values.status)
        && let Some(Fixed::Code(code)) = values.status
        && let Some(status) = ProjectStatus::from_orrery_code(code)
    {
        project.status = status;
    }
    // An area that's its countries' is worked out from them, as the save
    // ends ([`where_and_how::reconcile`]).
    if !values.in_countries && changed_by("regions", &|was| was.regions != values.regions) {
        project.regions = match values.regions.trim() {
            "" => None,
            regions => match crate::coverage::multipolygon(db(), &json!(regions)).await {
                Ok(regions) => Some(regions),
                Err(err) => {
                    tracing::warn!(?err, "A project form's area couldn't be read");
                    errors.push(FormError::at("regions", super::AREA_HELP));
                    None
                }
            },
        };
    }
    // A project at one place is pinned at the place picked, as an event is.
    // An address typed by hand is looked up once it's saved
    // (`Built::moves_address`); any other project's point is left as it is.
    if values.location_type == Some(DONE_AT_AN_ADDRESS) {
        let address = [
            Text::Address,
            Text::City,
            Text::State,
            Text::Zip,
            Text::Country,
        ]
        .map(|text| values.text(text).trim().to_string());
        let saved = original.saved().map(|saved| &saved.address);
        if let Some(point) = pinned_point(&values.latitude, &values.longitude, &address, saved)
            && saved.is_none_or(|saved| !saved.pinned_at(&values.latitude, &values.longitude))
        {
            project.point = Some(point);
            changed.insert("point".to_string());
        }
    }
    if let Managers::Found(accounts) = managers {
        let mut accounts = accounts.clone();
        // Its owner may always edit it, as the form says.
        if project.page_creator_id != Ulid::nil() && !accounts.contains(&project.page_creator_id) {
            accounts.push(project.page_creator_id);
        }
        if accounts != project.page_editor_ids.to_vec() {
            project.page_editor_ids = accounts.into_boxed_slice();
            changed.insert("managers".to_string());
        }
    }

    // The publications and investigators, saved apart.
    let rows_changed = |of: fn(&FormValues) -> Value| {
        let now = of(values);
        match original.saved() {
            None => now.as_array().is_some_and(|rows| !rows.is_empty()),
            Some(saved) => of(&saved.values) != now,
        }
        .then_some(now)
    };
    let references = match rows_changed(references_of) {
        None => None,
        Some(rows) => match record::references("references", &rows) {
            Ok(references) => Some(references),
            Err(refused) => {
                errors.push(FormError::general(refused.message));
                None
            }
        },
    };
    let investigators = match rows_changed(investigators_of) {
        None => None,
        Some(rows) => match record::investigators("investigators", &rows) {
            Ok(investigators) => Some(investigators),
            Err(refused) => {
                errors.push(FormError::general(refused.message));
                None
            }
        },
    };

    if !errors.is_empty() {
        return Ok(Err(errors));
    }

    // What the answers to where, when and how say of the older fields, or
    // the older fields of the answers, as what changed calls for.
    changed.extend(
        where_and_how::reconcile(&mut project, &before, at_home)
            .await?
            .into_iter()
            .map(str::to_string),
    );

    Ok(Ok(Built {
        project,
        changed,
        references,
        investigators,
    }))
}
