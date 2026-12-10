//! A project as its page shows it, and as the forms of the page written for
//! machines (Markdown, schema.org) describe it: everything they say, loaded
//! once, as orrery's `ProjectDetail` (src/project/detail.rs) loads it for its
//! project page.

use anyhow::Error;
use common::{
    linked_platform::LinkedPlatform, message::form::FormSummary, service::request, shared::db,
    social::Network,
};
use jiff::Timestamp;
use ulid::Ulid;

use super::{
    ProjectStatus,
    field::{DIFFICULTY_VOCABULARY, TIME_PER_PARTICIPATION},
    form::values::{Flag, WAYS},
    location::{AT_AN_ADDRESS, IN_A_RANGE, StoredLocation, Where},
};
use crate::{
    audience::Who,
    choice::{ChoiceList, ChoiceValue},
    component::detail_page::{PublishStatus, address::Address},
    entity::{Entity, EntityKind},
    participant_file::ParticipantFile,
    search::{link::FinderLink, query::Filter},
    share::Handles,
};

/// The address of the site the canonical addresses of pages are on.
const DOMAIN: &str = env!("DOMAIN");

/// The picture a project without one of its own is shown with.
pub const NO_IMAGE: &str = "/-static/img/no-project-image.png";

/// The path of the page of the project `slug`.
pub fn path(slug: &str) -> String {
    EntityKind::Project.path(slug)
}

/// The canonical address of the page of the project `slug`, which its share
/// tags, its canonical link and its Markdown name (Daniel, 2026-11-25).
pub fn page_url(slug: &str) -> String {
    format!("https://{DOMAIN}{}", path(slug))
}

/// How a project is taken part in, as its page labels it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavour {
    /// It takes contributions in a form hosted on SciStarter.
    Hosted,

    /// Its status is Pending.
    UnderConstruction,

    /// Everything else.
    OffSite,
}

impl Flavour {
    pub fn label(self) -> &'static str {
        match self {
            Flavour::Hosted => "SciStarter Hosted Project",
            Flavour::UnderConstruction => "Project Under Construction",
            Flavour::OffSite => "Off-site Project",
        }
    }

    /// What the label's explanation says.
    pub fn explanation(self) -> &'static str {
        match self {
            Flavour::Hosted => "This project is hosted on SciStarter!",
            Flavour::UnderConstruction => {
                "This project isn't ready for you to participate, but you can let the project leader know you'd like to join. We'll alert them and you'll hear from them soon!"
            }
            Flavour::OffSite => {
                "This project takes place outside of SciStarter. You'll have to tell us if you've joined the project in your dashboard (after clicking the visit link below) or below."
            }
        }
    }
}

/// How "How to get started" begins, before the project's own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening<'a> {
    /// What staff wrote in place of the standard words, as HTML.
    Written(&'a str),

    /// That it's an affiliate project whose form is on SciStarter.
    Hosted,

    /// How to connect an account on its platform.
    Platform(LinkedPlatform),

    /// That it's an affiliate project, taken part in on its website.
    Affiliate,

    /// Nothing: the project's words begin it.
    Plain,
}

/// A project's open main form, which participants take part in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainForm {
    pub form_id: Ulid,

    /// Where it's taken part in: the project's own signup page if it has
    /// one, else the form's page.
    pub href: String,
}

impl MainForm {
    /// The open main form `form` of a project whose signup page is
    /// `signup_url` (empty without one), if it can be reached: through the
    /// signup page, else its own published page.
    async fn reached(form: &FormSummary, signup_url: &str) -> Result<Option<MainForm>, Error> {
        let href = if signup_url.is_empty() {
            Entity::page_of(EntityKind::Form, form.form_id)
                .await?
                .filter(Entity::publish)
                .map(|page| page.canonical_path())
        } else {
            Some(signup_url.to_string())
        };

        Ok(href.map(|href| MainForm {
            form_id: form.form_id,
            href,
        }))
    }
}

/// A link to the project on a social network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Social {
    pub network: &'static str,
    pub url: String,
}

/// A media mention or publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub label: String,
    pub url: Option<String>,
}

/// A way of taking part a project offers, with the Project Finder's filter
/// for the projects taken part in that way, when it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Way {
    pub name: &'static str,
    pub filter: Option<Filter>,
}

/// Another project, which a project's page links to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    pub name: String,

    /// The path of its page.
    pub path: String,
}

/// The project or event a project is part of, while it is published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartOf {
    pub name: String,
    pub kind: EntityKind,

    /// The path of its page.
    pub path: String,
}

impl PartOf {
    /// What `target` is, while its page is published.
    async fn published(target: &str) -> Result<Option<PartOf>, Error> {
        let row = sqlx::query!(
            r#"SELECT e.slug AS "slug!", e.kind AS "kind!: EntityKind",
                      COALESCE(p.name, ev.name) AS "name!: String"
               FROM entities e
               LEFT JOIN projects p ON e.kind = 'Project' AND p.project_id = e.target
               LEFT JOIN events ev ON e.kind = 'Event' AND ev.event_id = e.target
               WHERE e.target = ? AND e.publish = 1 AND e.kind IN ('Project', 'Event')
               LIMIT 1"#,
            target
        )
        .fetch_optional(db())
        .await?;

        Ok(row.map(|row| PartOf {
            path: row.kind.path(&row.slug),
            kind: row.kind,
            name: row.name,
        }))
    }
}

/// A project as its page shows it.
#[derive(Debug, Clone)]
pub struct ProjectDetail {
    pub project_id: Ulid,
    pub slug: String,
    pub name: String,
    pub publish_status: PublishStatus,
    pub status: ProjectStatus,

    /// Its picture; empty for one without, which is shown with
    /// [`NO_IMAGE`].
    pub image: String,
    pub image_credit: String,

    /// The picture its page is shared with: the one its options name for
    /// that, else its own; empty for neither.
    pub share_image: String,

    /// Whether saying you took part records a contribution rather than a
    /// join (orrery's `options.click_is_participation`).
    pub click_is_participation: bool,

    pub presenter: String,
    pub goal: String,
    pub task: String,

    /// The description and how to get started, as stored (Quill Delta, or
    /// what they were written in before), and as HTML that's safe to show.
    pub description: String,
    pub description_html: String,
    pub how_to_join: String,
    pub how_to_join_html: String,

    /// The Deltas the description and how to get started were read as,
    /// when they weren't stored as Deltas yet, for the page to store so
    /// that later readings skip the conversion.
    pub normalized: Normalized,

    /// What staff wrote to begin "How to get started" in place of the
    /// standard words, as sanitized HTML: for a visitor signed in, and for
    /// one who isn't. Empty when staff wrote none.
    pub prefix_signed_in: String,
    pub prefix_signed_out: String,

    pub is_affiliate: bool,

    /// The platform an affiliate project is on, whose accounts SciStarter
    /// credits.
    pub platform: Option<LinkedPlatform>,

    /// Its open main form; `None` without one.
    pub form: Option<MainForm>,

    /// The project's open main form, reachable or not: the one whose data
    /// its editors download.
    pub data_form: Option<Ulid>,

    /// Its website.
    pub url: Option<String>,

    pub location: Where,

    /// The address of a project done at one place; empty for any other.
    pub address: Address,

    /// What the place leaves unsaid: a project at one place's other
    /// location details, or the description of a project's area.
    pub location_note: String,

    /// Its area as GeoJSON, when its location has a map to draw.
    pub coverage: Option<String>,

    /// The label and address of what came of it.
    pub outcomes: Option<(String, String)>,

    /// Its files for participants.
    pub resources: Vec<ParticipantFile>,

    /// Its how-to video, as (label, address).
    pub video: Option<(String, String)>,

    pub social: Vec<Social>,
    pub part_of: Option<PartOf>,

    /// What taking part costs, when it costs anything.
    pub total_expense: Option<f64>,

    pub android_app: Option<String>,
    pub ios_app: Option<String>,

    /// What participants need, as stored and as HTML that's safe to show.
    pub materials: String,
    pub materials_html: String,

    pub special_skills: String,

    /// Who it's for: open to everyone or which audiences, and its ages.
    pub who: Who,

    /// The values it picks of each list, in list order.
    pub activities: Vec<FinderLink>,
    pub topics: Vec<FinderLink>,

    /// The ways of taking part it offers, as the form asks them.
    pub ways: Vec<Way>,

    /// How often to take part (`participation_schedule`); empty when it
    /// doesn't say.
    pub frequency: String,

    /// How hard it is, in the form's words.
    pub difficulty: Option<&'static str>,

    /// How long taking part takes each time, when it says.
    pub average_time: Option<&'static str>,

    pub training_materials: Option<String>,
    pub classroom_materials: Option<String>,
    pub references: Vec<Reference>,

    /// The published projects it's connected to (`associated_projects`).
    pub connected: Vec<Linked>,

    /// The tags the viewer is shown.
    pub tags: Vec<String>,

    /// Who gave the project to SciStarter, when it came from a catalogue
    /// SciStarter imports.
    pub provided_by: Option<String>,

    /// When it ends, if it said.
    pub end: Option<Timestamp>,
    pub year_completed: Option<i64>,

    /// When it last changed, else when it was added.
    pub updated: Option<Timestamp>,

    /// Who made the last edits, which staff are told; none for anyone
    /// else.
    pub record: Option<StaffRecord>,

    /// Its accounts, as posts sharing it mention them.
    pub handles: Handles,
}

/// Who made a project's last edits, as orrery tells staff: who made the
/// update its page says it last had, and staff's last upkeep of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaffRecord {
    /// Who made the last update, by their address; empty when that isn't
    /// known.
    pub last_editor: String,

    /// Staff's last upkeep.
    pub internal_edit: Option<Edit>,
}

/// An edit, and who made it, by their address; empty when that isn't
/// known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub when: Timestamp,
    pub editor: String,
}

impl StaffRecord {
    /// The last edits to `project_id`, as the log has them: when it was
    /// last updated, if it ever was, and who made that update and the
    /// latest upkeep.
    async fn of(project_id: Ulid) -> Result<(Option<Timestamp>, StaffRecord), Error> {
        use common::message::{
            log::{LastEdits, LastEditsRequest},
            user::{UserDetailsBatchGetRequest, UserDetailsBatchGetResponse},
        };

        let edits: LastEdits =
            request("log.last_edits", LastEditsRequest { target: project_id }).await?;

        let user_ids: Vec<Ulid> = [&edits.update, &edits.housekeeping]
            .into_iter()
            .flatten()
            .filter_map(|edit| edit.user_id)
            .collect();
        let addresses: std::collections::HashMap<Ulid, String> = if user_ids.is_empty() {
            Default::default()
        } else {
            let found: UserDetailsBatchGetResponse = request(
                "user.admin.user_batch_get",
                UserDetailsBatchGetRequest { user_ids },
            )
            .await?;
            found
                .users
                .into_iter()
                .map(|user| (user.user_id, user.primary_email))
                .collect()
        };
        let editor = |edit: &common::message::log::Edit| {
            edit.user_id
                .and_then(|user_id| addresses.get(&user_id).cloned())
                .unwrap_or_default()
        };

        let updated = edits
            .update
            .as_ref()
            .and_then(|edit| Timestamp::try_from(edit.when.clone()).ok());
        let record = StaffRecord {
            last_editor: edits.update.as_ref().map(editor).unwrap_or_default(),
            internal_edit: edits.housekeeping.as_ref().and_then(|edit| {
                Some(Edit {
                    when: Timestamp::try_from(edit.when.clone()).ok()?,
                    editor: editor(edit),
                })
            }),
        };
        Ok((updated, record))
    }
}

/// See [`ProjectDetail::normalized`].
#[derive(Debug, Clone, Default)]
pub struct Normalized {
    pub description: Option<String>,
    pub how_to_join: Option<String>,
}

impl ProjectDetail {
    /// The project `project_id`, whose page is at `slug` and is `published`
    /// or not, as it's shown to someone who is staff or not (`is_staff`).
    pub async fn load(
        project_id: Ulid,
        slug: &str,
        published: bool,
        is_staff: bool,
    ) -> Result<ProjectDetail, Error> {
        let id = project_id.to_string();
        let row = sqlx::query!(
            r#"
            SELECT
                name,
                published_at IS NOT NULL as "ever_published!: bool",
                status as "status: ProjectStatus",
                presenter,
                goal,
                task,
                description,
                image,
                image_credit,
                opengraph_image,
                click_is_participation as "click_is_participation: bool",
                url,
                signup_url,
                video_url,
                video_label,
                twitter_name,
                facebook_page,
                instagram_page,
                linkedin_page,
                blog_url,
                how_to_join,
                prefix_how_to_logged_in,
                prefix_how_to_logged_out,
                is_affiliate as "is_affiliate: bool",
                is_inaturalist as "is_inaturalist: bool",
                location_type,
                location_landuse,
                regions_description,
                location_description,
                location_name,
                address,
                city,
                state,
                zip,
                country,
                other,
                outcomes_label,
                outcomes_link,
                total_expense,
                mobile_app_url_android,
                mobile_app_url_ios,
                materials,
                special_skills,
                entirely_online as "entirely_online: bool",
                on_demand as "on_demand: bool",
                in_person as "in_person: bool",
                indoors as "indoors: bool",
                outdoors as "outdoors: bool",
                participation_schedule,
                difficulty,
                time_per_participation,
                training_materials,
                classroom_materials,
                origin,
                specific_audience as "specific_audience: bool",
                limited_to,
                "end" as "end_at",
                year_completed,
                part_of,
                created,
                (SELECT geojson FROM coverage_display WHERE target = projects.project_id)
                    as "region_geojson: Option<String>"
            FROM projects
            WHERE project_id = ?
            "#,
            id
        )
        .fetch_optional(db())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Project not found: {project_id}"))?;

        let (
            tags,
            who,
            activities,
            topics,
            resources,
            references,
            forms,
            platform,
            part_of,
            connected,
            updated,
            record,
        ) = tokio::try_join!(
            async {
                sqlx::query_scalar!(
                    "SELECT tag FROM project_tags WHERE project_id = ? ORDER BY rowid",
                    id
                )
                .fetch_all(db())
                .await
                .map_err(Error::from)
            },
            Who::read(&id, row.specific_audience, &row.limited_to),
            picks(ChoiceList::Activity, &id),
            picks(ChoiceList::Topic, &id),
            async {
                sqlx::query_as!(
                    ParticipantFile,
                    "SELECT name, url FROM project_participant_files WHERE project_id = ? ORDER BY name, url",
                    id
                )
                .fetch_all(db())
                .await
                .map_err(Error::from)
            },
            super::reference::ProjectReference::get_for_entity(project_id),
            request::<Vec<FormSummary>>("user.forms.for_project", id.clone()),
            super::linked_platform::for_project(project_id, row.is_affiliate, row.is_inaturalist),
            async {
                match row.part_of.as_deref().filter(|target| !target.is_empty()) {
                    Some(target) => PartOf::published(target).await,
                    None => Ok(None),
                }
            },
            connected(&id),
            crate::component::detail_page::last_updated(project_id, &row.created),
            async {
                if is_staff {
                    StaffRecord::of(project_id).await.map(Some)
                } else {
                    Ok(None)
                }
            },
        )?;
        // Staff are told who made the last update, which is read as it's
        // logged now rather than as cached.
        let (updated, record) = match record {
            Some((Some(when), record)) => (Some(when), Some(record)),
            Some((None, record)) => (updated, Some(record)),
            None => (updated, None),
        };

        let trimmed = |text: &str| text.trim().to_string();
        let present = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());

        let signup_url = trimmed(&row.signup_url);
        let open_form = crate::hosted_form::open_main(forms);
        let form = match &open_form {
            Some(open_form) => MainForm::reached(open_form, &signup_url).await?,
            None => None,
        };
        let data_form = open_form.map(|form| form.form_id);

        let (location, coverage) = StoredLocation {
            location_type: &row.location_type,
            landuse: &row.location_landuse,
            regions_description: &row.regions_description,
            location_description: &row.location_description,
            city: &row.city,
            state: &row.state,
            country: &row.country,
            address: &row.address,
            regions: row.region_geojson.as_ref().and_then(Option::as_deref),
        }
        .read();
        let address = if row.location_type == AT_AN_ADDRESS {
            Address {
                name: trimmed(&row.location_name),
                street: trimmed(&row.address),
                city: trimmed(&row.city),
                state: trimmed(&row.state),
                zip: trimmed(&row.zip),
                country: trimmed(&row.country),
            }
        } else {
            Address::default()
        };
        let location_note = match row.location_type.as_str() {
            AT_AN_ADDRESS => trimmed(&row.other),
            IN_A_RANGE => trimmed(&row.location_description),
            _ => String::new(),
        };
        let ways = WAYS
            .iter()
            .filter(|(flag, _, _)| match flag {
                Flag::EntirelyOnline => row.entirely_online,
                Flag::OnDemand => row.on_demand,
                Flag::InPerson => row.in_person,
                Flag::Indoors => row.indoors,
                Flag::Outdoors => row.outdoors,
                Flag::DataVisualization => false,
            })
            .map(|(flag, name, _)| Way {
                name,
                filter: finder_filter(*flag),
            })
            .collect();

        let outcomes = match (row.outcomes_label.trim(), row.outcomes_link.trim()) {
            (label, link) if !label.is_empty() && !link.is_empty() => {
                Some((label.to_string(), link.to_string()))
            }
            _ => None,
        };

        // Read through the network, which takes a handle or an address for
        // either kind: `instagram_page` is an address, and `twitter_name` is
        // usually "@name" but sometimes a bare name or an address.
        // Its social media accounts in the form's order, then its blog, as
        // orrery's page lists them.
        let social = [
            ("Facebook", Network::Facebook, &row.facebook_page),
            ("Instagram", Network::Instagram, &row.instagram_page),
            ("LinkedIn", Network::Web, &row.linkedin_page),
            ("X", Network::X, &row.twitter_name),
            ("Blog", Network::Web, &row.blog_url),
        ]
        .into_iter()
        .filter_map(|(label, network, value)| {
            let account = network.link(value)?;
            Some(Social {
                network: label,
                url: account.href,
            })
        })
        .collect();

        let handles = Handles::of(
            &row.twitter_name,
            &row.instagram_page,
            &row.facebook_page,
            &row.linkedin_page,
        );

        let (description_html, description_delta) = crate::rich_text::rendered(&row.description);
        let (how_to_join_html, how_to_join_delta) = crate::rich_text::rendered(&row.how_to_join);

        Ok(ProjectDetail {
            project_id,
            slug: slug.to_string(),
            publish_status: PublishStatus::of(published, row.ever_published),
            status: row.status,
            share_image: present(&row.opengraph_image).unwrap_or_else(|| trimmed(&row.image)),
            click_is_participation: row.click_is_participation,
            image: trimmed(&row.image),
            image_credit: trimmed(&row.image_credit),
            presenter: trimmed(&row.presenter),
            goal: trimmed(&row.goal),
            task: trimmed(&row.task),
            description_html,
            description: row.description,
            how_to_join_html,
            how_to_join: row.how_to_join,
            normalized: Normalized {
                description: description_delta,
                how_to_join: how_to_join_delta,
            },
            prefix_signed_in: ammonia::clean(row.prefix_how_to_logged_in.trim()),
            prefix_signed_out: ammonia::clean(row.prefix_how_to_logged_out.trim()),
            is_affiliate: row.is_affiliate,
            platform,
            form,
            data_form,
            url: present(&row.url),
            location,
            address,
            location_note,
            coverage,
            outcomes,
            resources,
            video: present(&row.video_url).map(|url| (trimmed(&row.video_label), url)),
            social,
            part_of,
            total_expense: row.total_expense.filter(|expense| *expense > 0.0),
            android_app: present(&row.mobile_app_url_android),
            ios_app: present(&row.mobile_app_url_ios),
            // As the Vue page's `no-linkify` kept them.
            materials_html: crate::rich_text::html_with(
                &row.materials,
                crate::rich_text::Addresses::AsText,
            ),
            materials: row.materials,
            special_skills: trimmed(&row.special_skills),
            who,
            activities,
            topics,
            ways,
            frequency: said(trimmed(&row.participation_schedule)),
            difficulty: DIFFICULTY_VOCABULARY
                .iter()
                .copied()
                .find(|difficulty| *difficulty == row.difficulty.trim()),
            average_time: average_time(&row.time_per_participation),
            training_materials: present(&row.training_materials),
            classroom_materials: present(&row.classroom_materials),
            references: references
                .into_iter()
                .map(|reference| Reference {
                    url: present(&reference.url),
                    label: reference.label,
                })
                .collect(),
            connected,
            tags: tags
                .into_iter()
                .filter(|tag| crate::tag::shown_to(tag, is_staff))
                .collect(),
            provided_by: provided_by(&row.origin),
            end: row.end_at.as_deref().and_then(|end| end.parse().ok()),
            year_completed: row.year_completed,
            updated,
            record,
            handles,
            name: row.name,
        })
    }

    /// The address of its page.
    pub fn path(&self) -> String {
        path(&self.slug)
    }

    /// The canonical address of its page.
    pub fn page_url(&self) -> String {
        page_url(&self.slug)
    }

    /// The picture it's shown with: its own, else [`NO_IMAGE`].
    pub fn shown_image(&self) -> &str {
        if self.image.is_empty() {
            NO_IMAGE
        } else {
            &self.image
        }
    }

    /// How it's taken part in, which labels it and decides the panel's
    /// button: its open form first.
    pub fn flavour(&self) -> Flavour {
        if self.form.is_some() {
            Flavour::Hosted
        } else if self.status == ProjectStatus::Pending {
            Flavour::UnderConstruction
        } else {
            Flavour::OffSite
        }
    }

    /// Where it's done, a line to each part of an address for a project at
    /// one place, else a line naming the place.
    pub fn place_lines(&self) -> Vec<String> {
        let lines = self.address.lines();
        if !lines.is_empty() {
            return lines;
        }
        let label = self.location.label();
        if label.is_empty() {
            Vec::new()
        } else {
            vec![label.to_owned()]
        }
    }

    /// The location note, unless it's what names the place already.
    pub fn separate_location_note(&self) -> &str {
        if self.location_note == self.location.label() {
            ""
        } else {
            &self.location_note
        }
    }

    /// Whether it's over: complete or expired, or past the end it gave.
    pub fn has_ended(&self, now: Timestamp) -> bool {
        matches!(
            self.status,
            ProjectStatus::Complete | ProjectStatus::Expired
        ) || self.end.is_some_and(|end| end < now)
    }

    /// What its status says to a visitor, when it says anything: that it's
    /// done, or not yet begun.
    pub fn status_note(&self) -> Option<String> {
        match self.status {
            ProjectStatus::Complete => Some(match self.year_completed {
                Some(year) => format!("This project was completed in {year}."),
                None => "This project has been completed.".into(),
            }),
            ProjectStatus::Pending => Some("Coming soon! Check back later.".into()),
            _ => None,
        }
    }

    /// The how-to video's link text: its label, else "How to do" the
    /// project.
    pub fn video_text(&self) -> Option<String> {
        let (label, _) = self.video.as_ref()?;
        Some(if label.is_empty() {
            format!("How to do {}", self.name)
        } else {
            label.clone()
        })
    }

    /// Whether the page has a "How to get started" section.
    pub fn has_getting_started(&self) -> bool {
        self.is_affiliate || !self.how_to_join_html.trim().is_empty()
    }

    /// How "How to get started" begins for a visitor, signed in or not:
    /// what staff wrote for them first.
    pub fn opening(&self, signed_in: bool) -> Opening<'_> {
        let written = if signed_in {
            &self.prefix_signed_in
        } else {
            &self.prefix_signed_out
        };
        if !written.is_empty() {
            Opening::Written(written)
        } else if self.form.is_some() {
            Opening::Hosted
        } else if let Some(platform) = self.platform {
            Opening::Platform(platform)
        } else if self.is_affiliate {
            Opening::Affiliate
        } else {
            Opening::Plain
        }
    }
}

/// How long taking part takes, as `stored` (an orrery id for one of
/// [`TIME_PER_PARTICIPATION`]'s values, or its name) says, unless it says
/// nothing.
fn average_time(stored: &str) -> Option<&'static str> {
    let stored = stored.trim();
    let value = match stored.parse::<i64>() {
        Ok(id) => TIME_PER_PARTICIPATION.with_id(id),
        Err(_) => TIME_PER_PARTICIPATION.named(stored),
    };
    value.map(|(_, name)| name).filter(|name| *name != "---")
}

/// Who gave the project to SciStarter, as its page names them, from the
/// `origin` an import records; `None` for SciStarter's own, and for an
/// origin naming a person or an API.
fn provided_by(origin: &str) -> Option<String> {
    let origin = origin.trim();
    if origin.is_empty()
        || origin.eq_ignore_ascii_case("scistarter")
        || origin.contains('@')
        || origin.contains("API")
    {
        return None;
    }

    Some(
        match origin {
            "atlasoflivingaustralia" => "Atlas of Living Australia",
            "citsci" => "CitSci.org",
            "wilsoncenter" => "Federal Crowdsourcing and Citizen Science Catalog",
            "natures calendar" => "Nature's Calendar",
            "operatiob ruby throat" => "Operation Ruby Throat",
            other => other,
        }
        .to_owned(),
    )
}

/// The values of `list` that the project `id` picks, in list order.
async fn picks(list: ChoiceList, id: &str) -> Result<Vec<FinderLink>, Error> {
    Ok(ChoiceValue::picked_by(list, id)
        .await?
        .iter()
        .map(FinderLink::to_projects)
        .collect())
}

/// The Project Finder's filter for the projects taken part in a way, when
/// it has one.
fn finder_filter(way: Flag) -> Option<Filter> {
    match way {
        Flag::EntirelyOnline => Some(Filter::Online),
        Flag::Indoors => Some(Filter::Indoors),
        Flag::Outdoors => Some(Filter::Outdoors),
        Flag::OnDemand | Flag::InPerson | Flag::DataVisualization => None,
    }
}

/// How often to take part, as written, or nothing for the answers that
/// don't say: "Unspecified" and a bare "Other", which old forms offered.
fn said(frequency: String) -> String {
    if ["unspecified", "other"]
        .iter()
        .any(|unsaid| frequency.eq_ignore_ascii_case(unsaid))
    {
        String::new()
    } else {
        frequency
    }
}

/// The published projects the project `id` is connected to, in the order
/// they were given.
async fn connected(id: &str) -> Result<Vec<Linked>, Error> {
    let rows = sqlx::query!(
        r#"SELECT p.name AS "name!", e.slug AS "slug!"
           FROM project_associated_projects a
           JOIN entities e ON e.target = a.associated_project_id
                AND e.kind = 'Project' AND e.publish = 1
           JOIN projects p ON p.project_id = a.associated_project_id
           WHERE a.project_id = ?
           ORDER BY a.rowid"#,
        id
    )
    .fetch_all(db())
    .await?;

    Ok(rows
        .into_iter()
        .map(|row| Linked {
            path: path(&row.slug),
            name: row.name,
        })
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use assert2::check;

    use super::*;
    use crate::search::link::tests::project_link;

    pub(crate) fn at(rfc3339: &str) -> Timestamp {
        rfc3339.parse().unwrap()
    }

    /// Artifact InSPECtor, the design handoff's example: a published,
    /// active Zooniverse affiliate project.
    pub(crate) fn inspector() -> ProjectDetail {
        ProjectDetail {
            project_id: Ulid::nil(),
            slug: "artifact-inspector".into(),
            name: "Artifact InSPECtor".into(),
            publish_status: PublishStatus::Published,
            status: ProjectStatus::Active,
            image: "https://media.scistarter.org/inspector.png".into(),
            image_credit: String::new(),
            share_image: "https://media.scistarter.org/inspector.png".into(),
            click_is_participation: false,
            presenter: "NASA".into(),
            goal: "Help train a computer model to detect artifacts in space telescope data".into(),
            task: "Review telescope data and flag artifacts".into(),
            description: "Telescope images often contain false features.".into(),
            description_html: "<p>Telescope images often contain false features.</p>".into(),
            how_to_join: String::new(),
            how_to_join_html: String::new(),
            normalized: Normalized::default(),
            prefix_signed_in: String::new(),
            prefix_signed_out: String::new(),
            is_affiliate: true,
            platform: Some(LinkedPlatform::Zooniverse),
            form: None,
            data_form: None,
            url: Some("https://www.zooniverse.org/projects/inspector".into()),
            location: Where::Anywhere {
                landuse: String::new(),
            },
            address: Address::default(),
            location_note: String::new(),
            coverage: None,
            outcomes: None,
            resources: Vec::new(),
            video: Some((String::new(), "https://example.org/video".into())),
            social: Vec::new(),
            part_of: None,
            total_expense: None,
            android_app: None,
            ios_app: None,
            materials: "An internet-connected computer, tablet, or smartphone".into(),
            materials_html: "<p>An internet-connected computer, tablet, or smartphone</p>".into(),
            special_skills: String::new(),
            who: crate::audience::Who {
                audience: crate::audience::Audience {
                    specific: false,
                    groups: Vec::new(),
                    ages: crate::audience::tests::bands().from(18),
                    details: String::new(),
                },
                bands: crate::audience::tests::bands(),
            },
            activities: Vec::new(),
            topics: vec![
                project_link(ChoiceList::Topic, "physics", "Physics"),
                project_link(ChoiceList::Topic, "astronomy-space", "Astronomy & Space"),
            ],
            ways: Vec::new(),
            frequency: String::new(),
            difficulty: None,
            average_time: Some("Fifteen minutes"),
            training_materials: None,
            classroom_materials: None,
            references: Vec::new(),
            connected: Vec::new(),
            tags: vec!["nasa".into(), "universe".into()],
            provided_by: None,
            end: None,
            year_completed: None,
            updated: Some(at("2026-09-30T15:00:00Z")),
            record: None,
            handles: Handles::default(),
        }
    }

    /// A form hosted on SciStarter, at its page.
    pub(crate) fn hosted_form() -> MainForm {
        MainForm {
            form_id: Ulid::nil(),
            href: "/form/inspector".into(),
        }
    }

    #[test]
    fn each_way_of_taking_part_the_finder_filters_by_links_to_it() {
        check!(finder_filter(Flag::EntirelyOnline) == Some(Filter::Online));
        check!(finder_filter(Flag::Indoors) == Some(Filter::Indoors));
        check!(finder_filter(Flag::Outdoors) == Some(Filter::Outdoors));
        check!(finder_filter(Flag::OnDemand) == None);
        check!(finder_filter(Flag::InPerson) == None);
    }

    #[test]
    fn a_frequency_that_says_nothing_is_not_shown() {
        check!(said("Unspecified".into()) == "");
        check!(said("other".into()) == "");
        check!(said("Every few days".into()) == "Every few days");
        check!(said(String::new()) == "");
    }

    #[test]
    fn a_place_is_its_address_and_a_note_it_doesnt_already_say() {
        let mut project = inspector();
        check!(project.place_lines() == vec!["Global, anywhere on the planet"]);

        project.location = Where::At {
            address: "Leiden".into(),
        };
        project.address = Address {
            name: "Hortus Botanicus".into(),
            street: "Rapenburg 73".into(),
            city: "Leiden".into(),
            country: "The Netherlands".into(),
            ..Address::default()
        };
        project.location_note = "Meet at the gate.".into();
        check!(
            project.place_lines()
                == vec![
                    "Hortus Botanicus",
                    "Rapenburg 73",
                    "Leiden",
                    "The Netherlands"
                ]
        );
        check!(project.separate_location_note() == "Meet at the gate.");

        project.location = Where::Area {
            coverage: false,
            description: "The Chesapeake Bay".into(),
        };
        project.address = Address::default();
        project.location_note = "The Chesapeake Bay".into();
        check!(project.place_lines() == vec!["The Chesapeake Bay"]);
        check!(project.separate_location_note() == "");
    }

    #[test]
    fn a_hosted_form_labels_the_project_before_its_status() {
        let mut project = inspector();
        check!(project.flavour() == Flavour::OffSite);

        project.status = ProjectStatus::Pending;
        check!(project.flavour() == Flavour::UnderConstruction);

        project.form = Some(hosted_form());
        check!(project.flavour() == Flavour::Hosted);
    }

    #[test]
    fn a_project_has_ended_once_complete_or_past_its_end() {
        let now = at("2026-11-25T12:00:00Z");
        let mut project = inspector();
        check!(!project.has_ended(now));

        project.end = Some(at("2026-11-24T12:00:00Z"));
        check!(project.has_ended(now));

        project.end = None;
        project.status = ProjectStatus::Complete;
        check!(project.has_ended(now));
        check!(project.status_note().as_deref() == Some("This project has been completed."));
        project.year_completed = Some(2024);
        check!(project.status_note().as_deref() == Some("This project was completed in 2024."));
    }

    #[test]
    fn getting_started_opens_with_what_staff_wrote_then_the_form_then_the_platform() {
        let mut project = inspector();
        check!(project.opening(true) == Opening::Platform(LinkedPlatform::Zooniverse));

        project.form = Some(hosted_form());
        check!(project.opening(true) == Opening::Hosted);

        project.prefix_signed_out = "<p>Sign up first.</p>".into();
        check!(project.opening(false) == Opening::Written("<p>Sign up first.</p>"));
        check!(project.opening(true) == Opening::Hosted);

        project.form = None;
        project.platform = None;
        check!(project.opening(true) == Opening::Affiliate);
        project.is_affiliate = false;
        check!(project.opening(true) == Opening::Plain);
    }

    #[test]
    fn the_video_is_named_by_its_label_or_the_project() {
        let mut project = inspector();
        check!(project.video_text().as_deref() == Some("How to do Artifact InSPECtor"));
        project.video = Some(("Watch the tutorial".into(), "https://example.org/v".into()));
        check!(project.video_text().as_deref() == Some("Watch the tutorial"));
    }

    #[test]
    fn the_time_taken_is_read_by_id_or_name() {
        check!(average_time("209") == Some("Fifteen minutes"));
        check!(average_time("Fifteen minutes") == Some("Fifteen minutes"));
        check!(average_time("425") == None);
        check!(average_time("Unspecified") == None);
        check!(average_time("") == None);
    }

    #[test]
    fn imports_are_credited_to_their_catalogue() {
        check!(provided_by("citsci").as_deref() == Some("CitSci.org"));
        check!(provided_by("SciStarter") == None);
        check!(provided_by("API import by someone@example.org") == None);
        check!(provided_by("iNaturalist").as_deref() == Some("iNaturalist"));
        check!(provided_by("") == None);
    }
}
