use std::{collections::HashMap, sync::Arc};

use anyhow::Error;
use common::message::dashboard::PublicProfile;
use common::message::user::{
    BasicInfo, UserDisplayInfo, UserDisplayInfoBatchRequest, UserDisplayInfoBatchResponse,
    UserLegacyIdLookupRequest, UserLegacyIdLookupResponse,
};
use common::service::request;
use poem::{
    IntoResponse, Response, handler,
    session::Session,
    web::{Path, Query, RealIp, Redirect},
};
use sailfish::TemplateOnce;
use serde::Deserialize;
use ulid::Ulid;

use crate::component::{Component, Head, StandardLayout};
use crate::indexing::Directive;
use crate::middleware::authorization::Authenticated;
use crate::profile_card::ProfileCard;

/// Where `user`'s public profile is, if it's public: what a page that
/// names someone, by [`BasicInfo::display_handle`], links the name to.
pub fn public_link(user: &BasicInfo) -> Option<String> {
    (user.public && !user.protected).then(|| format!("/profile/{}", user.user_id))
}

/// What a project's editor pages call someone whose profile isn't public,
/// or who is protected, as orrery's `public_name` does.
pub const PRIVATE_USER: &str = "private user";

/// What a project's editor pages call someone who has no handle (or, in the
/// Volunteer Manager, no name either). Orrery calls them by their number;
/// hydra shows no numbers.
pub const NO_NAME: &str = "No name given";

/// Someone as a project's editor pages name them: the public's name for
/// them, as orrery's `public_name` has it, and their profile, if it's
/// public.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicName {
    pub name: String,
    pub link: Option<String>,
}

impl PublicName {
    fn of(user: UserDisplayInfo) -> PublicName {
        if user.private {
            PublicName {
                name: PRIVATE_USER.to_owned(),
                link: None,
            }
        } else {
            PublicName {
                name: if user.handle.trim().is_empty() {
                    NO_NAME.to_owned()
                } else {
                    user.handle
                },
                link: Some(format!("/profile/{}", user.user_id)),
            }
        }
    }
}

/// How many accounts one request for their names asks about.
const NAMES_AT_ONCE: usize = 500;

/// The [`PublicName`] of each of `ids` that is an account, in as many
/// requests as they need.
pub async fn public_names(ids: &[Ulid]) -> Result<HashMap<Ulid, PublicName>, Error> {
    let mut names = HashMap::with_capacity(ids.len());
    for part in ids.chunks(NAMES_AT_ONCE) {
        let found: UserDisplayInfoBatchResponse = request(
            "user.info.display_info_batch",
            UserDisplayInfoBatchRequest {
                user_ids: part.to_vec(),
            },
        )
        .await?;
        names.extend(
            found
                .users
                .into_iter()
                .map(|user| (user.user_id, PublicName::of(user))),
        );
    }
    Ok(names)
}

#[handler]
pub async fn public_profile_page(
    _session: &Session,
    RealIp(_client_ip): RealIp,
    Path(user_id): Path<String>,
    Authenticated(viewer_info): Authenticated,
) -> Result<Response, Error> {
    let target_id: Ulid = user_id
        .parse()
        .map_err(|err| anyhow::anyhow!("Invalid user id {}: {}", user_id, err))?;

    let viewer_is_target = viewer_info
        .as_ref()
        .map(|info| info.user_id == target_id)
        .unwrap_or(false);

    if viewer_is_target {
        return Ok(Redirect::see_other("/dashboard/profile").into_response());
    }

    let profile: PublicProfile =
        common::service::request("user.profile.public_get", target_id.to_string()).await?;

    // A page about one person, and nothing for search engines to show
    // (Daniel, 2026-12-17).
    Ok(Directive::NoIndex.declared_on(render_public_profile(viewer_info, profile).await?))
}

#[derive(Debug, Deserialize)]
pub struct LegacyRedirectQuery {
    #[serde(rename = "for")]
    pub for_id: Option<String>,
}

#[handler]
pub async fn legacy_profile_redirect(
    _session: &Session,
    Query(query): Query<LegacyRedirectQuery>,
    Authenticated(viewer_info): Authenticated,
) -> Result<Response, Error> {
    if let Some(for_id) = query.for_id.as_deref() {
        if let Ok(_ulid) = for_id.parse::<Ulid>() {
            return Ok(Redirect::see_other(format!("/profile/{}", for_id)).into_response());
        }

        if let Ok(legacy_id) = for_id.parse::<i32>() {
            let response: UserLegacyIdLookupResponse = common::service::request(
                "user.legacy_id.lookup",
                UserLegacyIdLookupRequest { legacy_id },
            )
            .await?;
            if let Some(user_id) = response.user_id {
                return Ok(Redirect::see_other(format!("/profile/{}", user_id)).into_response());
            }
        }
    }

    Ok(if viewer_info.is_some() {
        Redirect::see_other("/dashboard/profile").into_response()
    } else {
        Redirect::see_other("/login").into_response()
    })
}

async fn render_public_profile(
    viewer_info: Option<Arc<BasicInfo>>,
    profile: PublicProfile,
) -> Result<Response, Error> {
    let card = ProfileCard::from_public_profile(&profile);
    let title = if !profile.handle.is_empty() {
        format!("{} - SciStarter", profile.handle)
    } else {
        "Profile - SciStarter".to_string()
    };

    let content = PublicProfileContent { card };

    let layout = StandardLayout::new("/profile", content)
        .prepare(viewer_info)
        .await?;

    PublicProfilePage {
        title,
        head: Head::default().prepare(None).await?,
        layout,
    }
    .into_response(None)
    .await
}

#[derive(TemplateOnce)]
#[template(path = "profile.stpl.html")]
struct PublicProfilePage {
    title: String,
    head: <Head as Component>::Prepared,
    layout: <StandardLayout<PublicProfileContent> as Component>::Prepared,
}

#[derive(TemplateOnce)]
#[template(path = "profile_content.stpl.html")]
struct PublicProfileContent {
    card: ProfileCard,
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;

    fn user(handle: &str, private: bool) -> UserDisplayInfo {
        UserDisplayInfo {
            user_id: Ulid::from_parts(1, 1),
            handle: handle.to_owned(),
            image: String::new(),
            private,
        }
    }

    #[test]
    fn someone_is_named_as_orrery_names_them_but_never_by_number() {
        let public = PublicName::of(user("stargazer", false));
        check!(public.name == "stargazer");
        check!(public.link == Some(format!("/profile/{}", Ulid::from_parts(1, 1))));

        let private = PublicName::of(user("Private", true));
        check!(private.name == PRIVATE_USER);
        check!(private.link == None);

        check!(PublicName::of(user(" ", false)).name == NO_NAME);
    }
}
