use common::message::log::PageChange;
use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::Error;
use common::{
    insensitivestring::InsensitiveString, shared::db, timestring::TimeString,
    transaction::Immediate,
};
use ulid::Ulid;

use crate::{
    audience::SavedAudience,
    choice::{ChoiceList, ChoiceValue},
    contact::{Contact, ContactRole},
    exchange::SubmissionExchange,
    participant_file::ParticipantFile,
    peering::LoadStorePeered,
    submission::{Arrival, Submission, SubmissionKind, announce},
};

use strum::IntoEnumIterator;

use super::{
    ProjectParticipationDegree, ProjectPromotionTime, ProjectStatus,
    field::ProjectFieldType,
    field_source::FieldSource,
    where_and_how::{Months, Outside, When, countries_from_saved, countries_saved, key_of},
};

/// Container for all project fields.
///
/// ⚠️  **PERFORMANCE WARNING**: This structure loads ALL 100+ project fields from the database.
/// Only use when you actually need most/all fields. For common operations, use direct SQL queries:
///
/// ```rust
/// // ❌ DON'T: Loading full object just for name and status
/// let project = ProjectAll::load(ulid).await?;
/// println!("{}: {}", project.name, project.status);
///
/// // ✅ DO: Direct query for specific fields
/// let result = sqlx::query!(
///     r#"SELECT "name", "status" FROM "projects" WHERE "project_id" = ?"#,
///     ulid_str
/// ).fetch_one(db()).await?;
/// ```
///
/// This structure's primary purpose is for receiving data synchronizations. It should
/// not be used casually for other purposes, since there are more efficient options in most cases.
///
/// Note: The `tags_text` database column is NOT included here as it's
/// a computed field for FTS search optimization, not a real project field.
/// Tags are managed separately via the project_tags table, which keeps them in
/// the order they were given.
#[derive(Default, Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ProjectAll {
    pub project_id: Ulid,
    pub legacy_id: Option<i64>,
    pub legacy_v1_project_id: Option<i64>,
    pub legacy_v2_project_id: Option<i64>,
    pub foreign_id: Option<String>,

    // section Admin
    pub duplicate: bool,
    pub authoritative: bool,
    pub flagged: bool,
    pub is_test: bool,
    pub status: ProjectStatus,
    pub promotion_time: ProjectPromotionTime,
    pub promotion_target: Option<TimeString>,
    pub admin_notes: String,
    pub created: TimeString,
    pub wild_hope: bool,
    pub exchange: Option<String>,
    pub origin: String,
    pub suborigin: String,
    pub guid: String,
    pub opengraph_description: String,

    /// Whether saying you took part records a contribution rather than a
    /// join (orrery's `options.click_is_participation`).
    pub click_is_participation: bool,

    /// The picture the page is shared with in place of its own; empty for
    /// none (orrery's `options.opengraph_image`).
    pub opengraph_image: String,
    pub is_affiliate: bool,
    pub is_inaturalist: bool,
    pub inat_project_id: Option<i32>,
    pub welcomed: bool,
    pub page_creator_id: Ulid,        // NB was "owner"
    pub page_editor_ids: Box<[Ulid]>, // NB was "managers"
    pub extra: String,
    pub project_last_editor: Option<Ulid>,
    pub project_last_edited: Option<TimeString>,
    pub scistarter_last_editor: Option<Ulid>,
    pub scistarter_last_edited: Option<TimeString>,
    pub reviewed: bool,
    /// When it was first made public, or None while it never has been.
    pub published_at: Option<TimeString>,

    // section Project
    pub draft: bool,
    pub name: String,
    pub tags: indexmap::IndexSet<InsensitiveString>,
    pub participation_degree: ProjectParticipationDegree,
    pub participant_instructions: String,
    pub participant_instructions_email: String,
    pub participant_files: Box<[ParticipantFile]>,
    pub us_federally_funded: bool,
    pub presenter: String,
    pub goal: String,
    pub task: String,
    pub description: String,
    pub image: String,
    pub image_credit: String,
    pub connect_opaque_url: String,
    pub connect_opaque_url1: String,
    pub connect_opaque_url2: String,

    // section Contact
    pub contacts: Box<[Contact]>,

    // section Web
    pub url: String,
    pub video_url: String,
    pub video_label: String,
    pub blog_url: String,
    pub twitter_name: String,
    pub facebook_page: String,
    pub instagram_page: String,
    pub linkedin_page: String,

    // section Categorization
    /// The slugs of the project's topics, from the list [`crate::choice`]
    /// keeps.
    pub topics: BTreeSet<String>,
    pub fields_of_science: Box<[String]>,
    pub practices: Box<[String]>,
    pub practices_how: String,
    pub search_terms: String,
    pub difficulty: String, // choices = [[1, "Easy"], [2, "medium"], [3, "Difficult"]]
    pub diy: bool,

    // section Joining
    /// Whether it's for specific audiences, rather than open to everyone
    /// ([`crate::audience`]).
    #[serde(default)]
    pub specific_audience: bool,
    /// The slugs of the audiences it's for, from their list.
    #[serde(default)]
    pub audience_groups: BTreeSet<String>,
    /// The slugs of the age bands it suits, from the Audience list.
    pub audience: BTreeSet<String>,
    /// More about who it's for, in the organizer's words.
    #[serde(default)]
    pub limited_to: String,
    pub signup_url: String,
    pub prefix_how_to_logged_in: String,
    pub prefix_how_to_logged_out: String,
    pub how_to_join: String,
    pub outcomes_label: String,
    pub outcomes_link: String,
    pub time_required: String,
    pub training_materials: String,
    pub classroom_materials: String,
    pub consent_statement: String,
    pub consent_statement_date: Option<TimeString>,

    // section Relations
    pub part_of: Option<Ulid>,
    pub associated_projects: Box<[Ulid]>,

    // section Participants Need
    pub total_expense: Option<f32>,
    pub materials: String,
    pub gear: String,
    pub mobile_app_url_android: String,
    pub mobile_app_url_ios: String,
    pub mobile_app_url: String,

    // section Where
    pub location_type: String, // choices = ["Global, anywhere on the planet", "In a geographic location or range", "At a specific address"]
    pub entirely_online: bool,
    pub on_demand: bool,
    pub in_person: bool,
    pub indoors: bool,
    pub outdoors: bool,

    /// How, when and in which countries people take part, as the form asks
    /// it; the older fields above follow it
    /// ([`crate::project::where_and_how`]).
    pub take_part_online: bool,
    pub take_part_at_home: bool,
    pub take_part_outdoors: bool,
    pub take_part_at_a_place: bool,
    pub take_part_outside: Option<Outside>,
    pub take_part_when: Option<When>,
    pub take_part_months: Months,

    /// ISO 3166-1 alpha-2 codes, in the order chosen; its `regions` are
    /// their shapes.
    pub countries: Vec<String>,
    pub regions: Option<String>,
    pub regions_description: String,
    pub point: Option<String>,
    pub address: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,
    pub other: String,
    pub location_name: String,
    pub location_landuse: String,
    pub location_description: String,
    pub geographic_scope: Box<[String]>,
    pub united_nations_region: String,

    // section When
    pub begin: Option<TimeString>,
    pub end: Option<TimeString>,
    pub project_timing: String,
    pub participation_schedule: String,
    pub time_per_participation: String,
    pub year_started: Option<i32>,
    pub year_completed: Option<i32>,
    pub month_completed: Option<i32>,

    // section Skills
    pub participation_tasks: Box<[String]>,
    /// The slugs of the project's activities, likewise.
    pub activities: BTreeSet<String>,
    pub special_skills: String,

    // section Data
    pub data_results: String,
    pub data_aggregation: Box<[String]>,
    pub data_consent: Box<[String]>,
    pub data_visualization: bool,
    pub data_access: Box<[String]>,
    pub data_quality: bool,
    pub metadata_publication_url: String,
    pub data_publication_url: String,
    pub data_license: String,

    // section Outcomes
    pub intended_outcomes: Box<[String]>,
    pub outcome_other: String,

    // section Sponsors
    pub university_affiliation: String,
    pub sponsors: Box<[String]>,
    pub stakeholders: Box<[String]>,
    pub circuit_id: String,
    pub sustainable_development_goals: String,

    // section Field Source Tracking
    /// Source of this update for permission checking.
    /// If None, permission checking is bypassed (backward compatibility).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_source: Option<FieldSource>,

    /// Fields this update writes from a source other than `update_source`.
    /// Only consulted when `update_source` is set.
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    pub field_sources: Box<[(ProjectFieldType, FieldSource)]>,
}

impl ProjectAll {
    /// Who the project is for, as it's saved.
    pub fn saved_audience(&self) -> SavedAudience {
        SavedAudience {
            specific: self.specific_audience,
            groups: self.audience_groups.clone(),
            ages: self.audience.clone(),
            details: self.limited_to.clone(),
        }
    }

    /// Save `audience` as who the project is for.
    pub fn set_audience(&mut self, audience: SavedAudience) {
        self.specific_audience = audience.specific;
        self.audience_groups = audience.groups;
        self.audience = audience.ages;
        self.limited_to = audience.details;
    }

    /// This project with what does not tell one version of it from another
    /// set aside, so that two versions are the same project exactly when
    /// their canonical forms are equal: the order of the fields that are
    /// sets, which orrery does not keep, and the ids of the contacts, which
    /// are minted afresh whenever the contacts are written wholesale.
    pub fn canonical(mut self) -> ProjectAll {
        for set in [
            &mut self.fields_of_science,
            &mut self.practices,
            &mut self.geographic_scope,
            &mut self.participation_tasks,
            &mut self.data_aggregation,
            &mut self.data_consent,
            &mut self.data_access,
            &mut self.intended_outcomes,
            &mut self.sponsors,
            &mut self.stakeholders,
        ] {
            set.sort_unstable();
        }
        self.page_editor_ids.sort_unstable();
        self.associated_projects.sort_unstable();
        for contact in &mut self.contacts {
            contact.contact_id = Ulid::nil();
        }
        self
    }

    /// The source this update writes `field_type` from, given that the
    /// update as a whole comes from `default`.
    fn source_of(&self, field_type: ProjectFieldType, default: FieldSource) -> FieldSource {
        self.field_sources
            .iter()
            .find(|(field, _)| *field == field_type)
            .map_or(default, |(_, source)| *source)
    }

    /// The source recorded for each of the project's fields that has one.
    /// A row naming no field type is skipped (it might be an old or
    /// deprecated field), as is one naming no source.
    async fn recorded_sources(&self) -> Result<HashMap<ProjectFieldType, FieldSource>, Error> {
        let project_id_str = self.project_id.to_string();

        let existing_sources = sqlx::query!(
            "SELECT field_type, source FROM project_field_sources WHERE project_id = ?",
            project_id_str
        )
        .fetch_all(db())
        .await?;

        Ok(existing_sources
            .into_iter()
            .filter_map(|row| {
                let source = FieldSource::try_from(row.source.as_str()).ok()?;
                let field_type = ProjectFieldType::from_name(&row.field_type)?;
                Some((field_type, source))
            })
            .collect())
    }

    /// Gets the set of field types that are protected from this update
    /// (i.e., fields where the existing source has higher priority than the
    /// one the update writes them from)
    pub(crate) async fn get_protected_fields(
        &self,
        new_source: FieldSource,
    ) -> Result<HashSet<ProjectFieldType>, Error> {
        Ok(self
            .recorded_sources()
            .await?
            .into_iter()
            .filter(|(field_type, existing_source)| {
                !self
                    .source_of(*field_type, new_source)
                    .can_overwrite(*existing_source)
            })
            .map(|(field_type, _)| field_type)
            .collect())
    }

    /// Write every field but those `changed` from the source already
    /// recorded for it, so that storing this update records its own source
    /// for only what it changed, as an edit on the page does. A field with
    /// no source recorded is written from [`FieldSource::Legacy`], which,
    /// like having none, anything may overwrite.
    pub async fn keep_sources_except(
        &mut self,
        changed: &HashSet<ProjectFieldType>,
    ) -> Result<(), Error> {
        let recorded = self.recorded_sources().await?;
        self.field_sources = ProjectFieldType::iter()
            .filter(|field_type| !changed.contains(field_type))
            .map(|field_type| {
                let source = recorded
                    .get(&field_type)
                    .copied()
                    .unwrap_or(FieldSource::Legacy);
                (field_type, source)
            })
            .collect();
        Ok(())
    }

    /// Updates source tracking for all fields that were actually updated
    async fn update_source_tracking(
        &self,
        tx: &mut Immediate,
        source: FieldSource,
        protected: &HashSet<ProjectFieldType>,
    ) -> Result<(), Error> {
        let project_id_str = self.project_id.to_string();

        // Iterate over all field types using the EnumIter derive
        for field_type in ProjectFieldType::iter() {
            if !protected.contains(&field_type) {
                let field_type_str = field_type.to_string();
                let source_str = self.source_of(field_type, source).as_str();
                sqlx::query!(
                    "INSERT INTO project_field_sources (project_id, field_type, source) VALUES (?, ?, ?)
                     ON CONFLICT (project_id, field_type) DO UPDATE SET source = excluded.source",
                    project_id_str,
                    field_type_str,
                    source_str,
                )
                .execute(&mut *tx)
                .await?;
            }
        }

        Ok(())
    }

    /// Writes this project's columns and child rows, and, given `tracking`,
    /// records the sources of the fields it wrote, all in one transaction,
    /// then refreshes what is derived from the project's location.
    async fn write(
        &self,
        tracking: Option<(FieldSource, &HashSet<ProjectFieldType>)>,
    ) -> Result<(), Error> {
        let mut tx = Immediate::begin_with_retry(db(), None, None).await?;

        //let mut tx = db().begin().await?;

        let project_id = self.project_id.to_string();
        let page_creator_id = self.page_creator_id.to_string();
        let part_of = self.part_of.map(|u| u.to_string());
        let take_part_outside = key_of(self.take_part_outside, Outside::key);
        let take_part_when = key_of(self.take_part_when, When::key);
        let take_part_months = self.take_part_months.saved();
        let countries = countries_saved(&self.countries);

        sqlx::query!(
            r#"insert into projects (
          "project_id",
          "legacy_id",
          "legacy_v1_project_id",
          "legacy_v2_project_id",
          "foreign_id",
          "duplicate",
          "authoritative",
          "flagged",
          "is_test",
          "status",
          "promotion_time",
          "promotion_target",
          "admin_notes",
          "created",
          "wild_hope",
          "exchange",
          "origin",
          "suborigin",
          "guid",
          "opengraph_description",
          "is_affiliate",
          "is_inaturalist",
          "inat_project_id",
          "welcomed",
          "page_creator_id",
          "extra",
          "reviewed",
          "draft",
          "name",
          "participation_degree",
          "participant_instructions",
          "participant_instructions_email",
          "us_federally_funded",
          "presenter",
          "goal",
          "task",
          "description",
          "image",
          "image_credit",
          "connect_opaque_url",
          "connect_opaque_url1",
          "connect_opaque_url2",
          "url",
          "video_url",
          "video_label",
          "blog_url",
          "twitter_name",
          "facebook_page",
          "instagram_page",
          "practices_how",
          "search_terms",
          "difficulty",
          "diy",
          "signup_url",
          "prefix_how_to_logged_in",
          "prefix_how_to_logged_out",
          "how_to_join",
          "outcomes_label",
          "outcomes_link",
          "time_required",
          "training_materials",
          "classroom_materials",
          "consent_statement",
          "consent_statement_date",
          "part_of",
          "total_expense",
          "materials",
          "gear",
          "mobile_app_url_android",
          "mobile_app_url_ios",
          "mobile_app_url",
          "location_type",
          "entirely_online",
          "on_demand",
          "in_person",
          "indoors",
          "outdoors",
          "regions_description",
          "address",
          "city",
          "state",
          "zip",
          "country",
          "other",
          "location_name",
          "location_landuse",
          "location_description",
          "united_nations_region",
          "begin",
          "end",
          "project_timing",
          "participation_schedule",
          "time_per_participation",
          "year_started",
          "year_completed",
          "month_completed",
          "special_skills",
          "data_results",
          "data_visualization",
          "data_quality",
          "metadata_publication_url",
          "data_publication_url",
          "data_license",
          "outcome_other",
          "university_affiliation",
          "circuit_id",
          "sustainable_development_goals",
          "published_at",
          "specific_audience",
          "limited_to",
          "linkedin_page",
          "click_is_participation",
          "opengraph_image",
          "take_part_online",
          "take_part_at_home",
          "take_part_outdoors",
          "take_part_at_a_place",
          "take_part_outside",
          "take_part_when",
          "take_part_months",
          "countries",
          "regions",
          "point"
        ) values (
          ?1,
          ?109,
          ?2,
          ?3,
          ?4,
          ?5,
          ?6,
          ?7,
          ?8,
          ?9,
          ?10,
          ?11,
          ?12,
          ?13,
          ?14,
          ?15,
          ?16,
          ?17,
          ?18,
          ?19,
          ?20,
          ?21,
          ?22,
          ?23,
          ?24,
          ?25,
          ?26,
          ?27,
          ?28,
          ?29,
          ?30,
          ?31,
          ?32,
          ?33,
          ?34,
          ?35,
          ?36,
          ?37,
          ?38,
          ?39,
          ?40,
          ?41,
          ?42,
          ?43,
          ?44,
          ?45,
          ?46,
          ?47,
          ?48,
          ?49,
          ?50,
          ?51,
          ?52,
          ?53,
          ?54,
          ?55,
          ?56,
          ?57,
          ?58,
          ?59,
          ?60,
          ?61,
          ?62,
          ?63,
          ?64,
          ?65,
          ?66,
          ?67,
          ?68,
          ?69,
          ?70,
          ?71,
          ?72,
          ?73,
          ?74,
          ?75,
          ?76,
          ?77,
          ?78,
          ?79,
          ?80,
          ?81,
          ?82,
          ?83,
          ?84,
          ?85,
          ?86,
          ?87,
          ?88,
          ?89,
          ?90,
          ?91,
          ?92,
          ?93,
          ?94,
          ?95,
          ?96,
          ?97,
          ?98,
          ?99,
          ?100,
          ?101,
          ?102,
          ?103,
          ?104,
          ?105,
          ?106,
          ?110,
          ?111,
          ?112,
          ?113,
          ?114,
          ?115,
          ?116,
          ?117,
          ?118,
          ?119,
          ?120,
          ?121,
          ?122,
          ?123,
          case
            when ?107 is null then
              null
            when substr(?107, 1, 1) == '{' and substr(?107, -1, 1) == '}' then
              SetSRID(GeomFromGeoJSON(?107), 4326)
            else
              GeomFromEWKT(?107)
          end,
          case
            when ?108 is null then
              null
            when substr(?108, 1, 1) == '{' and substr(?108, -1, 1) == '}' then
              SetSRID(GeomFromGeoJSON(?108), 4326)
            else
              GeomFromEWKT(?108)
          end
        )
        on conflict ("project_id") do update set
          "legacy_id" = excluded."legacy_id",
          "legacy_v1_project_id" = excluded."legacy_v1_project_id",
          "legacy_v2_project_id" = excluded."legacy_v2_project_id",
          "foreign_id" = excluded."foreign_id",
          "duplicate" = excluded."duplicate",
          "authoritative" = excluded."authoritative",
          "flagged" = excluded."flagged",
          "is_test" = excluded."is_test",
          "status" = excluded."status",
          "promotion_time" = excluded."promotion_time",
          "promotion_target" = excluded."promotion_target",
          "admin_notes" = excluded."admin_notes",
          "created" = excluded."created",
          "wild_hope" = excluded."wild_hope",
          "exchange" = excluded."exchange",
          "origin" = excluded."origin",
          "suborigin" = excluded."suborigin",
          "guid" = excluded."guid",
          "opengraph_description" = excluded."opengraph_description",
          "click_is_participation" = excluded."click_is_participation",
          "opengraph_image" = excluded."opengraph_image",
          "is_affiliate" = excluded."is_affiliate",
          "is_inaturalist" = excluded."is_inaturalist",
          "inat_project_id" = excluded."inat_project_id",
          "welcomed" = excluded."welcomed",
          "page_creator_id" = excluded."page_creator_id",
          "extra" = excluded."extra",
          "reviewed" = excluded."reviewed",
          "published_at" = excluded."published_at",
          "draft" = excluded."draft",
          "name" = excluded."name",
          "participation_degree" = excluded."participation_degree",
          "participant_instructions" = excluded."participant_instructions",
          "participant_instructions_email" = excluded."participant_instructions_email",
          "us_federally_funded" = excluded."us_federally_funded",
          "presenter" = excluded."presenter",
          "goal" = excluded."goal",
          "task" = excluded."task",
          "description" = excluded."description",
          "image" = excluded."image",
          "image_credit" = excluded."image_credit",
          "connect_opaque_url" = excluded."connect_opaque_url",
          "connect_opaque_url1" = excluded."connect_opaque_url1",
          "connect_opaque_url2" = excluded."connect_opaque_url2",
          "url" = excluded."url",
          "video_url" = excluded."video_url",
          "video_label" = excluded."video_label",
          "blog_url" = excluded."blog_url",
          "twitter_name" = excluded."twitter_name",
          "facebook_page" = excluded."facebook_page",
          "instagram_page" = excluded."instagram_page",
          "practices_how" = excluded."practices_how",
          "search_terms" = excluded."search_terms",
          "difficulty" = excluded."difficulty",
          "diy" = excluded."diy",
          "signup_url" = excluded."signup_url",
          "prefix_how_to_logged_in" = excluded."prefix_how_to_logged_in",
          "prefix_how_to_logged_out" = excluded."prefix_how_to_logged_out",
          "how_to_join" = excluded."how_to_join",
          "outcomes_label" = excluded."outcomes_label",
          "outcomes_link" = excluded."outcomes_link",
          "time_required" = excluded."time_required",
          "training_materials" = excluded."training_materials",
          "classroom_materials" = excluded."classroom_materials",
          "consent_statement" = excluded."consent_statement",
          "consent_statement_date" = excluded."consent_statement_date",
          "part_of" = excluded."part_of",
          "total_expense" = excluded."total_expense",
          "materials" = excluded."materials",
          "gear" = excluded."gear",
          "mobile_app_url_android" = excluded."mobile_app_url_android",
          "mobile_app_url_ios" = excluded."mobile_app_url_ios",
          "mobile_app_url" = excluded."mobile_app_url",
          "location_type" = excluded."location_type",
          "entirely_online" = excluded."entirely_online",
          "on_demand" = excluded."on_demand",
          "in_person" = excluded."in_person",
          "indoors" = excluded."indoors",
          "outdoors" = excluded."outdoors",
          "regions_description" = excluded."regions_description",
          "address" = excluded."address",
          "city" = excluded."city",
          "state" = excluded."state",
          "zip" = excluded."zip",
          "country" = excluded."country",
          "other" = excluded."other",
          "location_name" = excluded."location_name",
          "location_landuse" = excluded."location_landuse",
          "location_description" = excluded."location_description",
          "united_nations_region" = excluded."united_nations_region",
          "begin" = excluded."begin",
          "end" = excluded."end",
          "project_timing" = excluded."project_timing",
          "participation_schedule" = excluded."participation_schedule",
          "time_per_participation" = excluded."time_per_participation",
          "year_started" = excluded."year_started",
          "year_completed" = excluded."year_completed",
          "month_completed" = excluded."month_completed",
          "special_skills" = excluded."special_skills",
          "data_results" = excluded."data_results",
          "data_visualization" = excluded."data_visualization",
          "data_quality" = excluded."data_quality",
          "metadata_publication_url" = excluded."metadata_publication_url",
          "data_publication_url" = excluded."data_publication_url",
          "data_license" = excluded."data_license",
          "outcome_other" = excluded."outcome_other",
          "university_affiliation" = excluded."university_affiliation",
          "circuit_id" = excluded."circuit_id",
          "sustainable_development_goals" = excluded."sustainable_development_goals",
          "specific_audience" = excluded."specific_audience",
          "limited_to" = excluded."limited_to",
          "linkedin_page" = excluded."linkedin_page",
          "take_part_online" = excluded."take_part_online",
          "take_part_at_home" = excluded."take_part_at_home",
          "take_part_outdoors" = excluded."take_part_outdoors",
          "take_part_at_a_place" = excluded."take_part_at_a_place",
          "take_part_outside" = excluded."take_part_outside",
          "take_part_when" = excluded."take_part_when",
          "take_part_months" = excluded."take_part_months",
          "countries" = excluded."countries",
          "regions" = excluded."regions",
          "point" = excluded."point"
        "#,
            project_id,
            self.legacy_v1_project_id,
            self.legacy_v2_project_id,
            self.foreign_id,
            self.duplicate,
            self.authoritative,
            self.flagged,
            self.is_test,
            self.status,
            self.promotion_time,
            self.promotion_target,
            self.admin_notes,
            self.created,
            self.wild_hope,
            self.exchange,
            self.origin,
            self.suborigin,
            self.guid,
            self.opengraph_description,
            self.is_affiliate,
            self.is_inaturalist,
            self.inat_project_id,
            self.welcomed,
            page_creator_id,
            self.extra,
            self.reviewed,
            self.draft,
            self.name,
            self.participation_degree,
            self.participant_instructions,
            self.participant_instructions_email,
            self.us_federally_funded,
            self.presenter,
            self.goal,
            self.task,
            self.description,
            self.image,
            self.image_credit,
            self.connect_opaque_url,
            self.connect_opaque_url1,
            self.connect_opaque_url2,
            self.url,
            self.video_url,
            self.video_label,
            self.blog_url,
            self.twitter_name,
            self.facebook_page,
            self.instagram_page,
            self.practices_how,
            self.search_terms,
            self.difficulty,
            self.diy,
            self.signup_url,
            self.prefix_how_to_logged_in,
            self.prefix_how_to_logged_out,
            self.how_to_join,
            self.outcomes_label,
            self.outcomes_link,
            self.time_required,
            self.training_materials,
            self.classroom_materials,
            self.consent_statement,
            self.consent_statement_date,
            part_of,
            self.total_expense,
            self.materials,
            self.gear,
            self.mobile_app_url_android,
            self.mobile_app_url_ios,
            self.mobile_app_url,
            self.location_type,
            self.entirely_online,
            self.on_demand,
            self.in_person,
            self.indoors,
            self.outdoors,
            self.regions_description,
            self.address,
            self.city,
            self.state,
            self.zip,
            self.country,
            self.other,
            self.location_name,
            self.location_landuse,
            self.location_description,
            self.united_nations_region,
            self.begin,
            self.end,
            self.project_timing,
            self.participation_schedule,
            self.time_per_participation,
            self.year_started,
            self.year_completed,
            self.month_completed,
            self.special_skills,
            self.data_results,
            self.data_visualization,
            self.data_quality,
            self.metadata_publication_url,
            self.data_publication_url,
            self.data_license,
            self.outcome_other,
            self.university_affiliation,
            self.circuit_id,
            self.sustainable_development_goals,
            self.regions,
            self.point,
            self.legacy_id,
            self.published_at,
            self.specific_audience,
            self.limited_to,
            self.linkedin_page,
            self.click_is_participation,
            self.opengraph_image,
            self.take_part_online,
            self.take_part_at_home,
            self.take_part_outdoors,
            self.take_part_at_a_place,
            take_part_outside,
            take_part_when,
            take_part_months,
            countries,
        )
        .execute(&mut tx)
        .await?;

        // The following all have to be fully written out, because there's
        // no way to parameterize the table and field names in a
        // compile-time checked SQLx query. We can't even use a macro to
        // manage it, because the query! macro requires a literal token
        // for the query, and we can't construct those at compile
        // time. Revisit this later.

        // "page_editor_ids",
        sqlx::query!(
            r#"delete from project_page_editors where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for user_id in self.page_editor_ids.iter() {
            let user_id = user_id.to_string();
            sqlx::query!(
                r#"insert into project_page_editors (
              "project_id",
              "user_id"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                user_id,
            )
            .execute(&mut tx)
            .await?;
        }

        // "project_last_editor",
        // "project_last_edited",
        // "scistarter_last_editor",
        // "scistarter_last_edited",
        // Not stored: when a project changed is the activity log's to say. The
        // change is logged once, by whatever made it, rather than here, where
        // every peer saving its copy would log it again.

        // "tags",
        sqlx::query!(
            r#"delete from project_tags where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.tags.iter() {
            let val = val.as_ref();

            sqlx::query!(
                r#"insert into project_tags (
              "project_id",
              "tag"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "participant_files",
        sqlx::query!(
            r#"delete from project_participant_files where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.participant_files.iter() {
            sqlx::query!(
                r#"insert into project_participant_files (
              "project_id",
              "name",
              "url"
            )
            values (
              ?,
              ?,
              ?
            )"#,
                project_id,
                val.name,
                val.url,
            )
            .execute(&mut tx)
            .await?;
        }

        // "contacts",
        sqlx::query!(
            r#"delete from project_contacts where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for contact in self.contacts.iter() {
            let contact_id = contact.contact_id.to_string();
            sqlx::query!(
                r#"insert into project_contacts (
              "contact_id",
              "project_id",
              "role",
              "name",
              "affiliation",
              "email",
              "phone",
              "address",
              "url"
            )
            values (
              ?,
              ?,
              ?,
              ?,
              ?,
              ?,
              ?,
              ?,
              ?
            )"#,
                contact_id,
                project_id,
                contact.role,
                contact.name,
                contact.affiliation,
                contact.email,
                contact.phone,
                contact.address,
                contact.url,
            )
            .execute(&mut tx)
            .await?;
        }

        // "topics", "audience", "audience_groups" and "activities",
        for (list, slugs) in [
            (ChoiceList::Topic, &self.topics),
            (ChoiceList::Audience, &self.audience),
            (ChoiceList::AudienceGroup, &self.audience_groups),
            (ChoiceList::Activity, &self.activities),
        ] {
            crate::choice::assign(&mut tx, &project_id, list, slugs).await?;
        }

        // "fields_of_science",
        sqlx::query!(
            r#"delete from project_fields_of_science where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.fields_of_science.iter() {
            sqlx::query!(
                r#"insert into project_fields_of_science (
              "project_id",
              "field_of_science"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "practices",
        sqlx::query!(
            r#"delete from project_practices where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.practices.iter() {
            sqlx::query!(
                r#"insert into project_practices (
              "project_id",
              "practice"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "associated_projects",
        sqlx::query!(
            r#"delete from project_associated_projects where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for assoc_id in self.associated_projects.iter() {
            let assoc_id = assoc_id.to_string();
            sqlx::query!(
                r#"insert into project_associated_projects (
              "project_id",
              "associated_project_id"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                assoc_id,
            )
            .execute(&mut tx)
            .await?;
        }

        // "geographic_scope",
        sqlx::query!(
            r#"delete from project_geographic_scopes where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.geographic_scope.iter() {
            sqlx::query!(
                r#"insert into project_geographic_scopes (
              "project_id",
              "geographic_scope"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "participation_tasks",
        sqlx::query!(
            r#"delete from project_participation_tasks where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.participation_tasks.iter() {
            sqlx::query!(
                r#"insert into project_participation_tasks (
              "project_id",
              "participation_task"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "data_aggregation",
        sqlx::query!(
            r#"delete from project_data_aggregations where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.data_aggregation.iter() {
            sqlx::query!(
                r#"insert into project_data_aggregations (
              "project_id",
              "data_aggregation"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "data_consent",
        sqlx::query!(
            r#"delete from project_data_consents where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.data_consent.iter() {
            sqlx::query!(
                r#"insert into project_data_consents (
              "project_id",
              "data_consent"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "data_access",
        sqlx::query!(
            r#"delete from project_data_access where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.data_access.iter() {
            sqlx::query!(
                r#"insert into project_data_access (
              "project_id",
              "data_access"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "intended_outcomes",
        sqlx::query!(
            r#"delete from project_intended_outcomes where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.intended_outcomes.iter() {
            sqlx::query!(
                r#"insert into project_intended_outcomes (
              "project_id",
              "intended_outcome"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "sponsors",
        sqlx::query!(
            r#"delete from project_sponsors where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.sponsors.iter() {
            sqlx::query!(
                r#"insert into project_sponsors (
              "project_id",
              "sponsor"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        // "stakeholders",
        sqlx::query!(
            r#"delete from project_stakeholders where project_id = ?"#,
            project_id
        )
        .execute(&mut tx)
        .await?;

        for val in self.stakeholders.iter() {
            sqlx::query!(
                r#"insert into project_stakeholders (
              "project_id",
              "stakeholder"
            )
            values (
              ?,
              ?
            )"#,
                project_id,
                val,
            )
            .execute(&mut tx)
            .await?;
        }

        if let Some((source, protected)) = tracking {
            self.update_source_tracking(&mut tx, source, protected)
                .await?;
        }

        crate::search::document::store_text(
            &mut tx,
            crate::rewrite::Described::Project,
            &project_id,
            &self.description,
        )
        .await?;

        tx.commit().await?;

        // Refreshed unconditionally rather than only when the footprint
        // moved: measuring one project against the region list costs a
        // couple of milliseconds here, and a save that quietly left the
        // cache behind would take a region search with it.
        if let Err(e) = crate::region::refresh_project(&self.project_id.to_string()).await {
            eprintln!("Region refresh for project {} failed: {e}", self.project_id);
        }

        Ok(())
    }

    /// Merges protected fields from current database state into a clone of self.
    /// Protected fields use values from `current`, non-protected fields use values from `self`.
    fn merge_protected(&self, current: &Self, protected: &HashSet<ProjectFieldType>) -> Self {
        macro_rules! merge_field {
            ($field:ident, $variant:ident) => {
                if protected.contains(&ProjectFieldType::$variant) {
                    current.$field.clone()
                } else {
                    self.$field.clone()
                }
            };
            ($field:ident, $variant:ident, copy) => {
                if protected.contains(&ProjectFieldType::$variant) {
                    current.$field
                } else {
                    self.$field
                }
            };
        }

        Self {
            project_id: self.project_id,
            update_source: self.update_source,
            field_sources: self.field_sources.clone(),

            // Identity fields
            legacy_id: merge_field!(legacy_id, LegacyId, copy),
            legacy_v1_project_id: merge_field!(legacy_v1_project_id, LegacyV1ProjectId, copy),
            legacy_v2_project_id: merge_field!(legacy_v2_project_id, LegacyV2ProjectId, copy),
            foreign_id: merge_field!(foreign_id, ForeignId),

            // Admin section
            duplicate: merge_field!(duplicate, Duplicate, copy),
            authoritative: merge_field!(authoritative, Authoritative, copy),
            flagged: merge_field!(flagged, Flagged, copy),
            is_test: merge_field!(is_test, IsTest, copy),
            status: merge_field!(status, Status, copy),
            promotion_time: merge_field!(promotion_time, PromotionTime, copy),
            promotion_target: merge_field!(promotion_target, PromotionTarget),
            admin_notes: merge_field!(admin_notes, AdminNotes),
            created: merge_field!(created, Created),
            wild_hope: merge_field!(wild_hope, WildHope, copy),
            exchange: merge_field!(exchange, Exchange),
            origin: merge_field!(origin, Origin),
            suborigin: merge_field!(suborigin, Suborigin),
            guid: merge_field!(guid, Guid),
            opengraph_description: merge_field!(opengraph_description, OpengraphDescription),
            click_is_participation: merge_field!(
                click_is_participation,
                ClickIsParticipation,
                copy
            ),
            opengraph_image: merge_field!(opengraph_image, OpengraphImage),
            is_affiliate: merge_field!(is_affiliate, IsAffiliate, copy),
            is_inaturalist: merge_field!(is_inaturalist, IsInaturalist, copy),
            inat_project_id: merge_field!(inat_project_id, InatProjectId, copy),
            welcomed: merge_field!(welcomed, Welcomed, copy),
            page_creator_id: merge_field!(page_creator_id, PageCreatorId, copy),
            page_editor_ids: merge_field!(page_editor_ids, PageEditorIds),
            extra: merge_field!(extra, Extra),
            project_last_editor: merge_field!(project_last_editor, ProjectLastEditor, copy),
            project_last_edited: merge_field!(project_last_edited, ProjectLastEdited),
            scistarter_last_editor: merge_field!(
                scistarter_last_editor,
                ScistarterLastEditor,
                copy
            ),
            scistarter_last_edited: merge_field!(scistarter_last_edited, ScistarterLastEdited),
            reviewed: merge_field!(reviewed, Reviewed, copy),
            published_at: merge_field!(published_at, PublishedAt),

            // Project section
            draft: merge_field!(draft, Draft, copy),
            name: merge_field!(name, Name),
            tags: merge_field!(tags, Tags),
            participation_degree: merge_field!(participation_degree, ParticipationDegree, copy),
            participant_instructions: merge_field!(
                participant_instructions,
                ParticipantInstructions
            ),
            participant_instructions_email: merge_field!(
                participant_instructions_email,
                ParticipantInstructionsEmail
            ),
            participant_files: merge_field!(participant_files, ParticipantFiles),
            us_federally_funded: merge_field!(us_federally_funded, UsFederallyFunded, copy),
            presenter: merge_field!(presenter, Presenter),
            goal: merge_field!(goal, Goal),
            task: merge_field!(task, Task),
            description: merge_field!(description, Description),
            image: merge_field!(image, Image),
            image_credit: merge_field!(image_credit, ImageCredit),
            connect_opaque_url: merge_field!(connect_opaque_url, ConnectOpaqueUrl),
            connect_opaque_url1: merge_field!(connect_opaque_url1, ConnectOpaqueUrl1),
            connect_opaque_url2: merge_field!(connect_opaque_url2, ConnectOpaqueUrl2),
            contacts: merge_field!(contacts, Contacts),

            // Web section
            url: merge_field!(url, Url),
            video_url: merge_field!(video_url, VideoUrl),
            video_label: merge_field!(video_label, VideoLabel),
            blog_url: merge_field!(blog_url, BlogUrl),
            twitter_name: merge_field!(twitter_name, TwitterName),
            facebook_page: merge_field!(facebook_page, FacebookPage),
            instagram_page: merge_field!(instagram_page, InstagramPage),
            linkedin_page: merge_field!(linkedin_page, LinkedinPage),

            // Categorization section
            topics: merge_field!(topics, Topics),
            fields_of_science: merge_field!(fields_of_science, FieldsOfScience),
            practices: merge_field!(practices, Practices),
            practices_how: merge_field!(practices_how, PracticesHow),
            search_terms: merge_field!(search_terms, SearchTerms),
            difficulty: merge_field!(difficulty, Difficulty),
            diy: merge_field!(diy, Diy, copy),
            specific_audience: merge_field!(specific_audience, SpecificAudience, copy),
            audience_groups: merge_field!(audience_groups, AudienceGroups),
            audience: merge_field!(audience, Audience),
            limited_to: merge_field!(limited_to, LimitedTo),

            // Joining section
            signup_url: merge_field!(signup_url, SignupUrl),
            prefix_how_to_logged_in: merge_field!(prefix_how_to_logged_in, PrefixHowToLoggedIn),
            prefix_how_to_logged_out: merge_field!(prefix_how_to_logged_out, PrefixHowToLoggedOut),
            how_to_join: merge_field!(how_to_join, HowToJoin),
            outcomes_label: merge_field!(outcomes_label, OutcomesLabel),
            outcomes_link: merge_field!(outcomes_link, OutcomesLink),
            time_required: merge_field!(time_required, TimeRequired),
            training_materials: merge_field!(training_materials, TrainingMaterials),
            classroom_materials: merge_field!(classroom_materials, ClassroomMaterials),
            consent_statement: merge_field!(consent_statement, ConsentStatement),
            consent_statement_date: merge_field!(consent_statement_date, ConsentStatementDate),

            // Relations section
            part_of: merge_field!(part_of, PartOf, copy),
            associated_projects: merge_field!(associated_projects, AssociatedProjects),

            // Participants Need section
            total_expense: merge_field!(total_expense, TotalExpense, copy),
            materials: merge_field!(materials, Materials),
            gear: merge_field!(gear, Gear),
            mobile_app_url_android: merge_field!(mobile_app_url_android, MobileAppUrlAndroid),
            mobile_app_url_ios: merge_field!(mobile_app_url_ios, MobileAppUrlIos),
            mobile_app_url: merge_field!(mobile_app_url, MobileAppUrl),

            // Where section
            location_type: merge_field!(location_type, LocationType),
            entirely_online: merge_field!(entirely_online, EntirelyOnline, copy),
            on_demand: merge_field!(on_demand, OnDemand, copy),
            in_person: merge_field!(in_person, InPerson, copy),
            indoors: merge_field!(indoors, Indoors, copy),
            outdoors: merge_field!(outdoors, Outdoors, copy),
            take_part_online: merge_field!(take_part_online, TakePartOnline, copy),
            take_part_at_home: merge_field!(take_part_at_home, TakePartAtHome, copy),
            take_part_outdoors: merge_field!(take_part_outdoors, TakePartOutdoors, copy),
            take_part_at_a_place: merge_field!(take_part_at_a_place, TakePartAtAPlace, copy),
            take_part_outside: merge_field!(take_part_outside, TakePartOutside, copy),
            take_part_when: merge_field!(take_part_when, TakePartWhen, copy),
            take_part_months: merge_field!(take_part_months, TakePartMonths, copy),
            countries: merge_field!(countries, Countries),
            regions: merge_field!(regions, Regions),
            regions_description: merge_field!(regions_description, RegionsDescription),
            point: merge_field!(point, Point),
            address: merge_field!(address, Address),
            city: merge_field!(city, City),
            state: merge_field!(state, State),
            zip: merge_field!(zip, Zip),
            country: merge_field!(country, Country),
            other: merge_field!(other, Other),
            location_name: merge_field!(location_name, LocationName),
            location_landuse: merge_field!(location_landuse, LocationLanduse),
            location_description: merge_field!(location_description, LocationDescription),
            geographic_scope: merge_field!(geographic_scope, GeographicScope),
            united_nations_region: merge_field!(united_nations_region, UnitedNationsRegion),

            // When section
            begin: merge_field!(begin, Begin),
            end: merge_field!(end, End),
            project_timing: merge_field!(project_timing, ProjectTiming),
            participation_schedule: merge_field!(participation_schedule, ParticipationSchedule),
            time_per_participation: merge_field!(time_per_participation, TimePerParticipation),
            year_started: merge_field!(year_started, YearStarted, copy),
            year_completed: merge_field!(year_completed, YearCompleted, copy),
            month_completed: merge_field!(month_completed, MonthCompleted, copy),

            // Skills section
            participation_tasks: merge_field!(participation_tasks, ParticipationTasks),
            activities: merge_field!(activities, Activities),
            special_skills: merge_field!(special_skills, SpecialSkills),

            // Data section
            data_results: merge_field!(data_results, DataResults),
            data_aggregation: merge_field!(data_aggregation, DataAggregation),
            data_consent: merge_field!(data_consent, DataConsent),
            data_visualization: merge_field!(data_visualization, DataVisualization, copy),
            data_access: merge_field!(data_access, DataAccess),
            data_quality: merge_field!(data_quality, DataQuality, copy),
            metadata_publication_url: merge_field!(
                metadata_publication_url,
                MetadataPublicationUrl
            ),
            data_publication_url: merge_field!(data_publication_url, DataPublicationUrl),
            data_license: merge_field!(data_license, DataLicense),

            // Outcomes section
            intended_outcomes: merge_field!(intended_outcomes, IntendedOutcomes),
            outcome_other: merge_field!(outcome_other, OutcomeOther),

            // Sponsors section
            university_affiliation: merge_field!(university_affiliation, UniversityAffiliation),
            sponsors: merge_field!(sponsors, Sponsors),
            stakeholders: merge_field!(stakeholders, Stakeholders),
            circuit_id: merge_field!(circuit_id, CircuitId),
            sustainable_development_goals: merge_field!(
                sustainable_development_goals,
                SustainableDevelopmentGoals
            ),
        }
    }
}

impl LoadStorePeered for ProjectAll {
    //type DatabaseKey<'k> = Ulid;
    type DatabaseKey = Ulid;

    const GROUP: &str = "project";
    const SPECIFIC: &str = "all";

    /// Whether the project is on iNaturalist, and which iNaturalist project
    /// it is, follow from its URL.
    async fn after_store(&self) -> Result<(), Error> {
        if let Err(err) = super::inaturalist::derive_link(self.project_id).await {
            tracing::error!(
                "Deriving the iNaturalist link of {}: {err:#}",
                self.project_id
            );
        }

        Ok(())
    }

    #[tracing::instrument]
    async fn save_to_database(&self) -> Result<(), Error> {
        let Some(source) = self.update_source else {
            return self.write(None).await;
        };

        // Fields whose recorded source outranks this update keep their
        // current values.
        let protected = self.get_protected_fields(source).await?;
        if protected.is_empty() {
            self.write(Some((source, &protected))).await
        } else {
            let current = Self::read_from_database(self.project_id).await?;
            self.merge_protected(&current, &protected)
                .write(Some((source, &protected)))
                .await
        }
    }

    #[tracing::instrument]
    //async fn read_from_database<'k>(_key: Self::DatabaseKey<'k>) -> Result<Self, Error> {
    async fn read_from_database(project_id: Self::DatabaseKey) -> Result<Self, Error> {
        let project_id_str = project_id.to_string();

        // Read main project data from projects table
        let project_row = sqlx::query!(
            r#"SELECT
                project_id, legacy_id, legacy_v1_project_id, legacy_v2_project_id, foreign_id,
                duplicate, authoritative, flagged, is_test, status,
                promotion_time, promotion_target, admin_notes, created, wild_hope,
                exchange, origin, suborigin, guid, opengraph_description,
                click_is_participation AS "click_is_participation: bool", opengraph_image,
                is_affiliate, is_inaturalist, inat_project_id, welcomed,
                page_creator_id, extra, reviewed, published_at, draft, name,
                participation_degree,
                participant_instructions, participant_instructions_email,
                us_federally_funded, presenter, goal, task, description,
                image, image_credit, connect_opaque_url, connect_opaque_url1,
                connect_opaque_url2, url, video_url, video_label, blog_url, twitter_name,
                facebook_page, instagram_page, linkedin_page, practices_how, search_terms,
                difficulty, diy, signup_url, prefix_how_to_logged_in,
                prefix_how_to_logged_out, how_to_join,
                outcomes_label, outcomes_link, time_required, training_materials,
                classroom_materials, consent_statement, consent_statement_date,
                part_of, total_expense, materials, gear,
                mobile_app_url_android, mobile_app_url_ios, mobile_app_url,
                location_type, entirely_online, on_demand, in_person,
                indoors, outdoors, regions_description, address, city, state,
                zip, country, other, location_name, location_landuse,
                location_description, united_nations_region, begin, end,
                project_timing, participation_schedule, time_per_participation,
                year_started, year_completed, month_completed, special_skills,
                data_results, data_visualization, data_quality,
                metadata_publication_url, data_publication_url, data_license,
                outcome_other, university_affiliation, circuit_id,
                sustainable_development_goals,
                specific_audience as "specific_audience: bool", limited_to,
                take_part_online, take_part_at_home, take_part_outdoors, take_part_at_a_place,
                take_part_outside, take_part_when, take_part_months, countries,
                AsGeoJSON(regions) as "regions: Option<String>", AsGeoJSON(point) as "point: Option<String>"
            FROM projects WHERE project_id = ?"#,
            project_id_str
        )
        .fetch_one(db())
        .await?;

        // Read array fields from separate tables
        let topics = ChoiceValue::of_target(ChoiceList::Topic, &project_id_str).await?;

        let fields_of_science = sqlx::query!(
            "SELECT field_of_science FROM project_fields_of_science WHERE project_id = ? ORDER BY field_of_science",
            project_id_str
        )
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| row.field_of_science)
        .collect::<Vec<_>>()
        .into_boxed_slice();

        let practices = sqlx::query!(
            "SELECT practice FROM project_practices WHERE project_id = ? ORDER BY practice",
            project_id_str
        )
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| row.practice)
        .collect::<Vec<_>>()
        .into_boxed_slice();

        let audience = ChoiceValue::of_target(ChoiceList::Audience, &project_id_str).await?;
        let audience_groups =
            ChoiceValue::of_target(ChoiceList::AudienceGroup, &project_id_str).await?;

        // Read contacts
        let contact_rows = sqlx::query!(
            "SELECT contact_id, role, name, affiliation, email, phone, address, url FROM project_contacts WHERE project_id = ?",
            project_id_str
        )
        .fetch_all(db())
        .await?;

        let mut contacts = Vec::new();
        for contact_row in contact_rows {
            let contact_id = contact_row
                .contact_id
                .parse::<Ulid>()
                .map_err(|e| anyhow::anyhow!("Invalid contact ULID: {}", e))?;
            let role = match contact_row.role.as_str() {
                "Manager" => ContactRole::Manager,
                "ContactPerson" => ContactRole::ContactPerson,
                "Technical" => ContactRole::Technical,
                "Notification" => ContactRole::Notification,
                _ => ContactRole::ContactPerson,
            };
            contacts.push(Contact {
                contact_id,
                role,
                name: contact_row.name,
                affiliation: contact_row.affiliation,
                email: contact_row.email,
                phone: contact_row.phone,
                address: contact_row.address,
                url: contact_row.url,
            });
        }

        // Read tags
        let tags = sqlx::query!(
            "SELECT tag FROM project_tags WHERE project_id = ? ORDER BY rowid",
            project_id_str
        )
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| InsensitiveString::from(row.tag))
        .collect::<indexmap::IndexSet<_>>();

        // Read participant files
        let participant_files = sqlx::query!(
            "SELECT name, url FROM project_participant_files WHERE project_id = ?",
            project_id_str
        )
        .fetch_all(db())
        .await?
        .into_iter()
        .map(|row| ParticipantFile {
            name: row.name,
            url: row.url,
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();

        // Parse main project fields
        let status = match project_row.status.as_str() {
            "Pending" => ProjectStatus::Pending,
            "Active" => ProjectStatus::Active,
            "Periodically Active" => ProjectStatus::PeriodicallyActive,
            "Hiatus" => ProjectStatus::Hiatus,
            "Complete" => ProjectStatus::Complete,
            "Hidden" => ProjectStatus::Hidden,
            "Expired" => ProjectStatus::Expired,
            _ => ProjectStatus::Active,
        };

        let promotion_time = match project_row.promotion_time.as_str() {
            "Promote at any time" => ProjectPromotionTime::PromoteAtAnyTime,
            "Do not promote" => ProjectPromotionTime::DoNotPromote,
            "Prefer promotion on the target date" => ProjectPromotionTime::PreferOnTargetDate,
            _ => ProjectPromotionTime::PromoteAtAnyTime,
        };

        let participation_degree = match project_row.participation_degree.as_str() {
            "Collegial" => ProjectParticipationDegree::Collegial,
            "Co-Created" => ProjectParticipationDegree::CoCreated,
            "Collaborative" => ProjectParticipationDegree::Collaborative,
            "Contributory" => ProjectParticipationDegree::Contributory,
            "Contractual" => ProjectParticipationDegree::Contractual,
            _ => ProjectParticipationDegree::Collegial,
        };

        Ok(ProjectAll {
            project_id,
            legacy_id: project_row.legacy_id,
            legacy_v1_project_id: project_row.legacy_v1_project_id,
            legacy_v2_project_id: project_row.legacy_v2_project_id,
            foreign_id: project_row.foreign_id,

            // Admin section
            duplicate: project_row.duplicate,
            authoritative: project_row.authoritative,
            flagged: project_row.flagged,
            is_test: project_row.is_test,
            status,
            promotion_time,
            promotion_target: project_row
                .promotion_target
                .map(|s| TimeString::try_from(s))
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid promotion_target TimeString: {}", e))?,
            admin_notes: project_row.admin_notes,
            created: TimeString::try_from(project_row.created)
                .map_err(|e| anyhow::anyhow!("Invalid created TimeString: {}", e))?,
            wild_hope: project_row.wild_hope,
            exchange: project_row.exchange,
            origin: project_row.origin,
            suborigin: project_row.suborigin,
            guid: project_row.guid,
            opengraph_description: project_row.opengraph_description,
            click_is_participation: project_row.click_is_participation,
            opengraph_image: project_row.opengraph_image,
            is_affiliate: project_row.is_affiliate,
            is_inaturalist: project_row.is_inaturalist,
            inat_project_id: project_row.inat_project_id.map(|i| i as i32),
            welcomed: project_row.welcomed,
            page_creator_id: project_row
                .page_creator_id
                .parse::<Ulid>()
                .map_err(|e| anyhow::anyhow!("Invalid page_creator_id ULID: {}", e))?,
            page_editor_ids: {
                let editor_rows = sqlx::query!(
                    "SELECT user_id FROM project_page_editors WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?;

                let mut editor_ids = Vec::new();
                for row in editor_rows {
                    let editor_id = row
                        .user_id
                        .parse::<Ulid>()
                        .map_err(|e| anyhow::anyhow!("Invalid editor ULID: {}", e))?;
                    editor_ids.push(editor_id);
                }
                editor_ids.into_boxed_slice()
            },
            extra: project_row.extra,
            // Editor tracking is managed via log entries, not database columns
            project_last_editor: None,
            project_last_edited: None,
            scistarter_last_editor: None,
            scistarter_last_edited: None,
            reviewed: project_row.reviewed,
            published_at: project_row
                .published_at
                .map(TimeString::try_from)
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid published_at TimeString: {}", e))?,

            // Project section
            draft: project_row.draft,
            name: project_row.name,
            tags,
            participation_degree,
            participant_instructions: project_row.participant_instructions,
            participant_instructions_email: project_row.participant_instructions_email,
            participant_files,
            us_federally_funded: project_row.us_federally_funded,
            presenter: project_row.presenter,
            goal: project_row.goal,
            task: project_row.task,
            description: project_row.description,
            image: project_row.image,
            image_credit: project_row.image_credit,
            connect_opaque_url: project_row.connect_opaque_url,
            connect_opaque_url1: project_row.connect_opaque_url1,
            connect_opaque_url2: project_row.connect_opaque_url2,

            // Contact section
            contacts: contacts.into_boxed_slice(),

            // Web section
            url: project_row.url,
            video_url: project_row.video_url,
            video_label: project_row.video_label,
            blog_url: project_row.blog_url,
            twitter_name: project_row.twitter_name,
            facebook_page: project_row.facebook_page,
            instagram_page: project_row.instagram_page,
            linkedin_page: project_row.linkedin_page,

            // Categorization section
            topics,
            fields_of_science,
            practices,
            practices_how: project_row.practices_how,
            search_terms: project_row.search_terms,
            difficulty: project_row.difficulty,
            diy: project_row.diy,

            // Joining section
            specific_audience: project_row.specific_audience,
            audience_groups,
            audience,
            limited_to: project_row.limited_to,
            signup_url: project_row.signup_url,
            prefix_how_to_logged_in: project_row.prefix_how_to_logged_in,
            prefix_how_to_logged_out: project_row.prefix_how_to_logged_out,
            how_to_join: project_row.how_to_join,
            outcomes_label: project_row.outcomes_label,
            outcomes_link: project_row.outcomes_link,
            time_required: project_row.time_required,
            training_materials: project_row.training_materials,
            classroom_materials: project_row.classroom_materials,
            consent_statement: project_row.consent_statement,
            consent_statement_date: project_row
                .consent_statement_date
                .map(|s| TimeString::try_from(s))
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid consent_statement_date TimeString: {}", e))?,

            // Relations section
            part_of: project_row
                .part_of
                .map(|s| s.parse::<Ulid>())
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid part_of ULID: {}", e))?,
            associated_projects: {
                let associated = sqlx::query!(
                    "SELECT associated_project_id FROM project_associated_projects WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?;

                let mut project_ids = Vec::new();
                for row in associated {
                    let associated_id = row.associated_project_id.parse::<Ulid>().map_err(|e| {
                        anyhow::anyhow!("Invalid associated_project_id ULID: {}", e)
                    })?;
                    project_ids.push(associated_id);
                }
                project_ids.into_boxed_slice()
            },

            // Participants Need section
            total_expense: project_row.total_expense.map(|f| f as f32),
            materials: project_row.materials,
            gear: project_row.gear,
            mobile_app_url_android: project_row.mobile_app_url_android,
            mobile_app_url_ios: project_row.mobile_app_url_ios,
            mobile_app_url: project_row.mobile_app_url,

            // Where section
            location_type: project_row.location_type,
            entirely_online: project_row.entirely_online,
            on_demand: project_row.on_demand,
            in_person: project_row.in_person,
            indoors: project_row.indoors,
            outdoors: project_row.outdoors,
            take_part_online: project_row.take_part_online,
            take_part_at_home: project_row.take_part_at_home,
            take_part_outdoors: project_row.take_part_outdoors,
            take_part_at_a_place: project_row.take_part_at_a_place,
            take_part_outside: Outside::from_key(&project_row.take_part_outside),
            take_part_when: When::from_key(&project_row.take_part_when),
            take_part_months: Months::from_saved(&project_row.take_part_months),
            countries: countries_from_saved(&project_row.countries),
            regions_description: project_row.regions_description,
            address: project_row.address,
            city: project_row.city,
            state: project_row.state,
            zip: project_row.zip,
            country: project_row.country,
            other: project_row.other,
            location_name: project_row.location_name,
            location_landuse: project_row.location_landuse,
            location_description: project_row.location_description,
            united_nations_region: project_row.united_nations_region,
            point: project_row.point.flatten(),
            regions: project_row.regions.flatten(),

            // When section
            begin: project_row
                .begin
                .map(|s| TimeString::try_from(s))
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid begin TimeString: {}", e))?,
            end: project_row
                .end
                .map(|s| TimeString::try_from(s))
                .transpose()
                .map_err(|e| anyhow::anyhow!("Invalid end TimeString: {}", e))?,
            project_timing: project_row.project_timing,
            participation_schedule: project_row.participation_schedule,
            time_per_participation: project_row.time_per_participation,
            year_started: project_row.year_started.map(|i| i as i32),
            year_completed: project_row.year_completed.map(|i| i as i32),
            month_completed: project_row.month_completed.map(|i| i as i32),

            // Skills section
            special_skills: project_row.special_skills,

            // Data section
            data_results: project_row.data_results,
            data_visualization: project_row.data_visualization,
            data_quality: project_row.data_quality,
            metadata_publication_url: project_row.metadata_publication_url,
            data_publication_url: project_row.data_publication_url,
            data_license: project_row.data_license,

            // Read remaining array fields
            participation_tasks: {
                let tasks = sqlx::query!(
                    "SELECT participation_task FROM project_participation_tasks WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.participation_task)
                .collect::<Vec<_>>();
                tasks.into_boxed_slice()
            },
            activities: ChoiceValue::of_target(ChoiceList::Activity, &project_id_str).await?,
            geographic_scope: {
                let scopes = sqlx::query!(
                    "SELECT geographic_scope FROM project_geographic_scopes WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.geographic_scope)
                .collect::<Vec<_>>();
                scopes.into_boxed_slice()
            },
            data_aggregation: {
                let aggregations = sqlx::query!(
                    "SELECT data_aggregation FROM project_data_aggregations WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.data_aggregation)
                .collect::<Vec<_>>();
                aggregations.into_boxed_slice()
            },
            data_consent: {
                let consents = sqlx::query!(
                    "SELECT data_consent FROM project_data_consents WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.data_consent)
                .collect::<Vec<_>>();
                consents.into_boxed_slice()
            },
            data_access: {
                let access = sqlx::query!(
                    "SELECT data_access FROM project_data_access WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.data_access)
                .collect::<Vec<_>>();
                access.into_boxed_slice()
            },
            intended_outcomes: {
                let outcomes = sqlx::query!(
                    "SELECT intended_outcome FROM project_intended_outcomes WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.intended_outcome)
                .collect::<Vec<_>>();
                outcomes.into_boxed_slice()
            },
            sponsors: {
                let sponsors = sqlx::query!(
                    "SELECT sponsor FROM project_sponsors WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.sponsor)
                .collect::<Vec<_>>();
                sponsors.into_boxed_slice()
            },
            stakeholders: {
                let stakeholders = sqlx::query!(
                    "SELECT stakeholder FROM project_stakeholders WHERE project_id = ?",
                    project_id_str
                )
                .fetch_all(db())
                .await?
                .into_iter()
                .map(|row| row.stakeholder)
                .collect::<Vec<_>>();
                stakeholders.into_boxed_slice()
            },

            // Outcomes section
            outcome_other: project_row.outcome_other,

            // Sponsors section (additional fields)
            university_affiliation: project_row.university_affiliation,
            circuit_id: project_row.circuit_id,
            sustainable_development_goals: project_row.sustainable_development_goals,

            update_source: None,
            field_sources: Box::default(),
        })
    }
}

/// Persist a brand-new project and its page entity, then tell whoever should
/// hear of it. This is the single source of truth for project creation, shared
/// by the admin "Add Project" handler, the public `/add/project` form, the
/// partner API and the ALA import — callers build the `ProjectAll` with
/// whatever fields they collect and set the system fields (page_creator_id,
/// created, origin, authoritative, status, draft); this function gives the
/// project its integer id and handles the persistence/entity/notification
/// sequence.
///
/// `publish` controls the page entity's visibility (public submissions pass
/// `false` so the project stays unpublished pending review, unless
/// [`SubmissionExchange::publishes_for`] says otherwise). `exchange` is the
/// exchange it was submitted through, whose queue it waits in when it is not
/// published. `submission` says how it arrived; see
/// [`crate::submission::announce`] for who is told. Returns the entity slug.
pub async fn persist_new_project(
    mut project: ProjectAll,
    publish: bool,
    user_id: Ulid,
    submission: Submission,
    exchange: Option<&SubmissionExchange>,
) -> Result<String, Error> {
    use common::service::log_activity;

    let project_id = project.project_id;
    let name = project.name.clone();

    if project.legacy_id.is_none() {
        project.legacy_id = Some(next_legacy_id().await?);
    }

    project.exchange = exchange.map(|exchange| exchange.exchange_id.clone());
    // Published as it arrives, it never waits in a review queue.
    project.reviewed |= publish;

    // Save (and distribute to peers) via LoadStorePeered.
    let source = project.update_source;
    project.store().await?;
    if let Err(e) = crate::geocode::place_project(project_id, source).await {
        eprintln!("Placing new project {project_id} failed: {e}");
    }

    let slug = create_page_entity(project_id, &name, publish).await?;

    log_activity(
        None,
        PageChange::ProjectCreate,
        user_id,
        project_id,
        format!("name={name}"),
    )
    .await?;

    let arrival = Arrival {
        kind: SubmissionKind::Project,
        id: project_id,
        creator: user_id,
        exchange,
        published: publish,
        submission: &submission,
    };

    // The project exists whether or not the mail about it could be queued.
    if let Err(err) = announce(arrival).await {
        tracing::error!(%project_id, ?err, "Could not tell everyone of a new project");
    }

    Ok(slug)
}

/// Where the integer ids of projects created here begin. Partners know
/// projects by integer id (the v1 API answers with one, and takes one back as
/// `scistarter_id`), so every project needs one. orrery's are its entity ids
/// plus 100,000,000 (about 100,013,000 as of October 2026), so starting here
/// keeps the two apart while both create projects.
pub const LEGACY_ID_DOMAIN: i64 = 200_000_000;

/// The integer id for a new project, never one already given.
async fn next_legacy_id() -> Result<i64, Error> {
    let floor = sqlx::query_scalar!(
        r#"SELECT max(legacy_id) AS "highest: i64" FROM projects WHERE legacy_id >= ?"#,
        LEGACY_ID_DOMAIN
    )
    .fetch_one(db())
    .await?
    .unwrap_or(LEGACY_ID_DOMAIN);

    common::sequence::next("project-legacy-id", floor).await
}

/// Create a project's page entity, its slug made from `name`, with the
/// requested publish state — it becomes resolvable at /projects/<slug> only
/// once published. Returns the slug.
pub async fn create_page_entity(
    project_id: Ulid,
    name: &str,
    publish: bool,
) -> Result<String, Error> {
    use crate::entity::{Entity, EntityKind, EntityTarget};

    let entity =
        Entity::new_by_name(name, EntityKind::Project, EntityTarget::Ulid(project_id)).await?;
    let entity = Entity::new_with_publish(
        entity.slug(),
        *entity.kind(),
        entity.target().clone(),
        publish,
    );
    let slug = entity.slug().to_string();
    entity.store().await?;

    Ok(slug)
}
