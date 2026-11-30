//! A project's page.

use std::{collections::HashMap, sync::Arc};

use anyhow::Error;
use common::{
    message::user::{
        BasicInfo, BookmarkCheckRequest, BookmarkCheckResponse, ProjectJoinCheckRequest,
        ProjectJoinCheckResponse,
    },
    service::request,
    shared::db,
    timestring::TimeString,
};
use sailfish::TemplateOnce;
use ulid::Ulid;

use super::{
    ContactDisplay, DetailPageKind, DetailPageStatus, EditableFields, GetStartedGuidance,
    LastChanged, ManagerDisplay, OpenGraph, ParticipantCount, PlatformAccountForm,
    PlatformAccountOutcome, PlatformAccountVisitor, PublishStatus, ReviewForDisplay,
    cached_project_reviews, contacts, edit_permission, enrich_reviews, likes, managers,
    page_response, saved_platform_username, shown_tags,
};
use crate::{
    choice::ChoiceList,
    component::{Component, Head, detail_page_edit::choice_field_value},
    lazy_cache::get_cached,
    local_time::{TimeFormat, local_time},
    participant_file::ParticipantFile,
    peering::LoadStorePeered,
    project::ProjectStatus,
};

/// The page of the project `target_id`, before it's loaded.
pub struct ProjectPage {
    pub slug: String,
    pub target_id: Ulid,
    /// Whether the page is published, which staff are shown.
    pub published: bool,
    /// The path and query the page was requested at, which signing in from
    /// it comes back to.
    pub return_to: String,
}

impl ProjectPage {
    /// The whole page, served at `path`.
    pub async fn response(
        self,
        user_info: Option<Arc<BasicInfo>>,
        path: String,
    ) -> Result<poem::Response, Error> {
        let content = self.prepare(user_info.clone()).await?;

        let mut head = Head::default().with_maplibre();
        if content.can_edit {
            head = head.with_quill();
        }
        let open_graph = OpenGraph {
            title: content.name.clone(),
            description: content.meta_description.clone(),
            image: content.image.clone(),
        };

        page_response(content, head, open_graph, path, user_info).await
    }
}

#[derive(TemplateOnce)]
#[template(path = "pages/project_page_content.stpl.html")]
pub struct ProjectPageContent {
    pub slug: String,
    pub target_id: String,
    pub publish_status: PublishStatus,

    // Hero
    pub name: String,
    pub presenter: String,
    pub image: String,
    pub image_credit: String,
    pub url: String,
    pub status: DetailPageStatus,

    // Engagement
    pub like_count: i64,
    pub user_has_liked: bool,
    pub saved: bool,
    pub joined: bool,

    // Info cards
    pub goal: String,
    pub task: String,
    pub description: String,
    /// Plain-text excerpt of the description, for the og:description share tag.
    pub meta_description: String,
    pub how_to_join: String,
    /// Whether the project credits participation to the participant's
    /// SciStarter account.
    pub is_affiliate: bool,
    /// What the "How to Get Started" box says ahead of `how_to_join`.
    pub guidance: GetStartedGuidance,

    // Location
    pub entirely_online: bool,
    pub location_name: String,
    /// Name of the geographic area a NEAR-located project covers ("Middleborough,
    /// MA"). Projects imported without an address carry their only human-readable
    /// location here, so the Where card must show it.
    pub regions_description: String,
    pub location_description: String,
    pub address: String,
    pub city: String,
    pub state: String,
    pub zip: String,
    pub country: String,
    pub has_point: bool,

    // More Info accordion
    pub total_expense: String,
    pub time_per_participation: String,
    /// The slugs of the project's audiences, as its choice field holds them.
    pub audiences: String,
    pub participation_schedule: String,
    pub mobile_app_url: String,
    pub mobile_app_url_ios: String,
    pub mobile_app_url_android: String,
    pub training_materials: String,
    pub classroom_materials: String,
    pub participant_files: Vec<ParticipantFile>,
    pub video_url: String,

    // Social media
    pub twitter_name: String,
    pub facebook_page: String,
    pub instagram_page: String,

    pub tags: Vec<String>,

    // Metadata
    pub last_updated: Option<TimeString>,
    pub member_count: i64,

    pub contacts: Vec<ContactDisplay>,
    /// Non-staff page managers (editors), shown to editors only.
    pub managers: Vec<ManagerDisplay>,

    pub user_info: Option<Arc<BasicInfo>>,

    // Reviews
    pub reviews: Vec<ReviewForDisplay>,
    pub review_count: i64,

    // Editing permissions
    pub can_edit: bool,
    pub is_staff_editor: bool,

    /// Additional editable fields, for editors only.
    pub additional_fields: Vec<crate::component::detail_page_edit::AdditionalField>,

    /// The project's hosted forms, for its editors, who may see what was sent
    /// through them. `None` for anyone else.
    pub forms: Option<crate::hosted_form::FormLinks>,

    pub fields: EditableFields,
}

impl Component for ProjectPage {
    type Param = Option<Arc<BasicInfo>>;
    type Prepared = ProjectPageContent;

    async fn prepare(self, user_info: Self::Param) -> Result<Self::Prepared, Error> {
        let id_str = self.target_id.to_string();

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
                url,
                video_url,
                twitter_name,
                facebook_page,
                instagram_page,
                how_to_join,
                entirely_online as "entirely_online: bool",
                location_name,
                regions_description,
                location_description,
                address,
                city,
                state,
                zip,
                country,
                total_expense,
                time_per_participation,
                training_materials,
                classroom_materials,
                mobile_app_url,
                mobile_app_url_android,
                mobile_app_url_ios,
                participation_schedule,
                point IS NOT NULL as "has_point: bool",
                created,
                is_affiliate as "is_affiliate: bool",
                is_inaturalist as "is_inaturalist: bool",
                prefix_how_to_logged_in,
                prefix_how_to_logged_out
            FROM projects
            WHERE project_id = ?
            "#,
            id_str
        )
        .fetch_optional(db())
        .await?
        .ok_or_else(|| anyhow::anyhow!("Project not found: {}", self.target_id))?;

        let project_id = self.target_id;

        let linked_platform = crate::project::linked_platform::for_project(
            project_id,
            row.is_affiliate,
            row.is_inaturalist,
        )
        .await?;

        let (
            tags,
            audiences,
            participant_files,
            (like_count, user_has_liked),
            (saved, joined),
            (reviews, review_count),
            member_count,
            last_edited_str,
            (can_edit, is_staff_editor),
            platform_username,
        ) = tokio::try_join!(
            async {
                sqlx::query_scalar!(
                    "SELECT tag FROM project_tags WHERE project_id = ? ORDER BY tag",
                    id_str
                )
                .fetch_all(db())
                .await
                .map_err(Error::from)
            },
            // Audiences, as the editor's choice field holds them
            choice_field_value(ChoiceList::Audience, &id_str),
            // Participant files (additional resources): a list of name -> URL pairs.
            async {
                sqlx::query!(
                    "SELECT name, url FROM project_participant_files WHERE project_id = ? ORDER BY name, url",
                    id_str
                )
                .fetch_all(db())
                .await
                .map(|rows| {
                    rows.into_iter()
                        .map(|row| ParticipantFile {
                            name: row.name,
                            url: row.url,
                        })
                        .collect::<Vec<_>>()
                })
                .map_err(Error::from)
            },
            likes(project_id, user_info.as_deref()),
            // Whether the visitor saved and joined the project
            async {
                if let Some(ref user) = user_info {
                    let (saved, joined) = tokio::try_join!(
                        async {
                            let resp: BookmarkCheckResponse = request(
                                "user.bookmarks.check",
                                BookmarkCheckRequest {
                                    user_id: user.user_id,
                                    project_id: id_str.clone(),
                                },
                            )
                            .await?;
                            Ok::<_, Error>(resp.has_bookmark)
                        },
                        async {
                            let resp: ProjectJoinCheckResponse = request(
                                "user.joins.check",
                                ProjectJoinCheckRequest {
                                    user_id: user.user_id,
                                    project_id: id_str.clone(),
                                },
                            )
                            .await?;
                            Ok::<_, Error>(resp.has_joined)
                        },
                    )?;
                    Ok((saved, joined))
                } else {
                    Ok((false, false))
                }
            },
            // Reviews: cached per-project (public list + total public count).
            async {
                let resp = cached_project_reviews(project_id).await?;
                let reviews = enrich_reviews(resp.reviews).await?;
                Ok::<_, Error>((reviews, resp.count))
            },
            // Member count (lazy cached)
            async {
                let cached = get_cached(&ParticipantCount { project_id }).await?;
                cached
                    .parse::<i64>()
                    .map_err(|e| anyhow::anyhow!("parse member count: {e}"))
            },
            // Last changed (lazy cached)
            async {
                get_cached(&LastChanged {
                    target_id: project_id,
                })
                .await
            },
            edit_permission(
                user_info.as_deref(),
                DetailPageKind::Project.page(project_id)
            ),
            // The visitor's username on the platform that credits this project
            async {
                match (linked_platform, &user_info) {
                    (Some(platform), Some(user)) => {
                        Ok::<_, Error>(Some(saved_platform_username(user.user_id, platform).await?))
                    }
                    _ => Ok(None),
                }
            },
        )?;

        let tags = shown_tags(tags, is_staff_editor);
        let contacts = contacts(DetailPageKind::Project, &id_str).await?;
        let managers = if can_edit {
            managers(DetailPageKind::Project, &id_str).await?
        } else {
            Vec::new()
        };

        let additional_fields = if can_edit {
            crate::component::detail_page_edit::load_additional_fields(
                &id_str,
                DetailPageKind::Project,
            )
            .await
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        // Render editable fields from the row we already loaded — no extra queries.
        let field_values: HashMap<&'static str, String> = HashMap::from([
            ("presenter", row.presenter.clone()),
            ("name", row.name.clone()),
            ("url", row.url.clone()),
            ("goal", row.goal.clone()),
            ("task", row.task.clone()),
            ("description", row.description.clone()),
            (
                "entirely_online",
                (if row.entirely_online { "true" } else { "false" }).to_string(),
            ),
            ("location_name", row.location_name.clone()),
            ("regions_description", row.regions_description.clone()),
            ("location_description", row.location_description.clone()),
            ("address", row.address.clone()),
            ("city", row.city.clone()),
            ("state", row.state.clone()),
            ("zip", row.zip.clone()),
            ("country", row.country.clone()),
            ("how_to_join", row.how_to_join.clone()),
            ("video_url", row.video_url.clone()),
            (
                "total_expense",
                row.total_expense.map(|v| v.to_string()).unwrap_or_default(),
            ),
            ("time_per_participation", row.time_per_participation.clone()),
            ("audiences", audiences.clone()),
            ("participation_schedule", row.participation_schedule.clone()),
            ("mobile_app_url_android", row.mobile_app_url_android.clone()),
            ("mobile_app_url_ios", row.mobile_app_url_ios.clone()),
            ("mobile_app_url", row.mobile_app_url.clone()),
            ("training_materials", row.training_materials.clone()),
            ("classroom_materials", row.classroom_materials.clone()),
            ("facebook_page", row.facebook_page.clone()),
            ("twitter_name", row.twitter_name.clone()),
            ("instagram_page", row.instagram_page.clone()),
            ("tags", tags.join(", ")),
        ]);
        let fields =
            EditableFields::render(&id_str, DetailPageKind::Project, can_edit, &field_values).await;

        let forms = if can_edit {
            Some(crate::hosted_form::FormLinks::of_project(self.target_id).await)
        } else {
            None
        };

        let status: DetailPageStatus = row.status.into();
        let last_updated = if last_edited_str.is_empty() {
            TimeString::try_from(row.created).ok()
        } else {
            TimeString::try_from(last_edited_str).ok()
        };

        let (description_html, description_delta) =
            crate::rich_text::rendered(&row.description);
        let (how_to_join_html, how_to_join_delta) =
            crate::rich_text::rendered(&row.how_to_join);

        let meta_description = common::quill::delta_to_excerpt(
            description_delta.as_deref().unwrap_or(&row.description),
            200,
        );

        // Save back normalized Delta so future renders skip conversion
        if description_delta.is_some() || how_to_join_delta.is_some() {
            tokio::spawn(async move {
                if let Some(delta) = description_delta {
                    let field = crate::project::field::ProjectField {
                        project_id,
                        field: crate::project::field::ProjectFieldValue::Description(delta),
                        source: None,
                    };
                    if let Err(e) = field.store().await {
                        tracing::warn!("Failed to save normalized description delta: {e}");
                    }
                }
                if let Some(delta) = how_to_join_delta {
                    let field = crate::project::field::ProjectField {
                        project_id,
                        field: crate::project::field::ProjectFieldValue::HowToJoin(delta),
                        source: None,
                    };
                    if let Err(e) = field.store().await {
                        tracing::warn!("Failed to save normalized how_to_join delta: {e}");
                    }
                }
            });
        }

        let guidance = GetStartedGuidance::for_project(
            user_info.is_some(),
            row.prefix_how_to_logged_in,
            row.prefix_how_to_logged_out,
            row.is_affiliate,
            linked_platform.map(|platform| PlatformAccountForm {
                target_id: id_str.clone(),
                platform,
                project_name: row.name.clone(),
                project_url: row.url.clone(),
                visitor: match platform_username {
                    Some(saved) => PlatformAccountVisitor::SignedIn { saved },
                    None => PlatformAccountVisitor::SignedOut {
                        return_to: self.return_to.clone(),
                    },
                },
                changing: false,
                outcome: PlatformAccountOutcome::Unsubmitted,
            }),
        );

        Ok(ProjectPageContent {
            fields,
            slug: self.slug,
            publish_status: PublishStatus::of(self.published, row.ever_published),
            target_id: id_str,
            name: row.name,
            presenter: row.presenter,
            image: row.image,
            image_credit: row.image_credit,
            url: row.url,
            status,
            like_count,
            user_has_liked,
            saved,
            joined,
            goal: row.goal,
            task: row.task,
            description: description_html,
            meta_description,
            how_to_join: how_to_join_html,
            is_affiliate: row.is_affiliate,
            guidance,
            entirely_online: row.entirely_online,
            location_name: row.location_name,
            regions_description: row.regions_description,
            location_description: row.location_description,
            address: row.address,
            city: row.city,
            state: row.state,
            zip: row.zip,
            country: row.country,
            has_point: row.has_point,
            total_expense: row
                .total_expense
                .map(|v| {
                    if v == 0.0 {
                        "Free".to_string()
                    } else {
                        format!("${:.2}", v)
                    }
                })
                .unwrap_or_default(),
            time_per_participation: row.time_per_participation,
            audiences,
            participation_schedule: row.participation_schedule,
            mobile_app_url: row.mobile_app_url,
            mobile_app_url_ios: row.mobile_app_url_ios,
            mobile_app_url_android: row.mobile_app_url_android,
            training_materials: row.training_materials,
            classroom_materials: row.classroom_materials,
            participant_files,
            video_url: row.video_url,
            twitter_name: row.twitter_name,
            facebook_page: row.facebook_page,
            instagram_page: row.instagram_page,
            tags,
            last_updated,
            member_count,
            contacts,
            managers,
            user_info,
            reviews,
            review_count,
            can_edit,
            is_staff_editor,
            additional_fields,
            forms,
        })
    }
}
