use common::message::dashboard::{PublicProfile, PublicProfileVisibility, UserProfile};
use common::social::{Account, Network};
use sailfish::TemplateOnce;
use ulid::Ulid;

/// Renders the visible, share-safe portion of a user's profile.
/// Shared between the private `/dashboard/profile` view and the
/// public `/profile/:user_id` view.
///
/// `is_self` controls whether edit chrome appears, with the links to the
/// account's public pages; `target_user_id` is `Some` for the view of somebody
/// else who accepts messages, and drives the "Send a message" button. `visible` is `false` when the public
/// view is restricted — the template then renders a privacy placeholder
/// rather than profile content.
#[derive(TemplateOnce)]
#[template(path = "dashboard/_partials/profile_card.stpl.html")]
pub struct ProfileCard {
    pub user_id: Ulid,
    pub handle: String,
    pub first_name: String,
    pub last_name: String,
    pub image: Option<String>,
    pub bio: Option<String>,
    pub home_page: Option<String>,
    pub facebook_url: Option<String>,
    pub twitter_profile: Option<String>,
    pub instagram_profile: Option<String>,
    pub inat_username: Option<String>,
    pub zooniverse_username: Option<String>,
    pub orcid: Option<String>,
    pub scientist: bool,
    pub educator: bool,
    pub ambassador: Option<String>,
    pub date_joined: String,
    pub is_self: bool,
    /// Whether the account is an Ambassador, by the directory's own test, so
    /// that its own view links to its Ambassador profile.
    pub is_ambassador: bool,
    pub visible: bool,
    pub target_user_id: Option<Ulid>,
}

impl ProfileCard {
    /// The account's own view of itself; `is_ambassador` as
    /// `user.certificates.program_status` answers it.
    pub fn from_user_profile(profile: &UserProfile, is_ambassador: bool) -> Self {
        let zooniverse_username = if profile.zooniverse_username.is_empty() {
            None
        } else {
            Some(profile.zooniverse_username.clone())
        };

        ProfileCard {
            user_id: profile.user_id,
            handle: profile.handle.clone(),
            first_name: profile.first_name.clone(),
            last_name: profile.last_name.clone(),
            image: profile.image.clone(),
            bio: profile.bio.clone(),
            home_page: profile.home_page.clone(),
            facebook_url: profile.facebook_url.clone(),
            twitter_profile: profile.twitter_profile.clone(),
            instagram_profile: profile.instagram_profile.clone(),
            inat_username: profile.inat_username.clone(),
            zooniverse_username,
            orcid: profile.orcid.clone(),
            scientist: profile.scientist,
            educator: profile.educator,
            ambassador: profile.ambassador.clone(),
            date_joined: profile.date_joined.clone(),
            is_self: true,
            is_ambassador,
            visible: true,
            target_user_id: None,
        }
    }

    pub fn from_public_profile(profile: &PublicProfile) -> Self {
        ProfileCard {
            user_id: profile.user_id,
            handle: profile.handle.clone(),
            first_name: profile.first_name.clone(),
            last_name: profile.last_name.clone(),
            image: profile.image.clone(),
            bio: profile.bio.clone(),
            home_page: profile.home_page.clone(),
            facebook_url: profile.facebook_url.clone(),
            twitter_profile: profile.twitter_profile.clone(),
            instagram_profile: profile.instagram_profile.clone(),
            inat_username: profile.inat_username.clone(),
            zooniverse_username: profile.zooniverse_username.clone(),
            orcid: profile.orcid.clone(),
            scientist: profile.scientist,
            educator: profile.educator,
            ambassador: profile.ambassador.clone(),
            date_joined: profile.date_joined.clone(),
            is_self: false,
            is_ambassador: false,
            visible: profile.visibility == PublicProfileVisibility::Public,
            target_user_id: profile.accept_messages.then_some(profile.user_id),
        }
    }

    /// The account's links elsewhere that can be followed, in the order the
    /// card shows them. A value naming nothing that can be linked, such as an
    /// address on another site in a handle field, is left out.
    pub fn social(&self) -> Vec<(Network, Account)> {
        [
            (Network::Web, &self.home_page),
            (Network::Facebook, &self.facebook_url),
            (Network::X, &self.twitter_profile),
            (Network::Instagram, &self.instagram_profile),
        ]
        .into_iter()
        .filter_map(|(network, value)| {
            let account = network.link(value.as_deref()?)?;
            Some((network, account))
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert2::check;

    fn card(is_self: bool, is_ambassador: bool) -> ProfileCard {
        ProfileCard {
            user_id: Ulid::from_string("01HQ3Z8Y6V2N4J5K7M8P9R0S1A").unwrap(),
            handle: String::from("birder"),
            first_name: String::from("Ada"),
            last_name: String::from("Lovelace"),
            image: None,
            bio: None,
            home_page: Some(String::from("javascript:alert(1)")),
            facebook_url: Some(String::from("https://www.facebook.com/profile.php?id=12")),
            twitter_profile: Some(String::from("https://twitter.com/ada_l")),
            instagram_profile: Some(String::from("@ada.l")),
            inat_username: None,
            zooniverse_username: None,
            orcid: None,
            scientist: false,
            educator: false,
            ambassador: None,
            date_joined: String::from("Jan 2, 2025"),
            is_self,
            is_ambassador,
            visible: true,
            target_user_id: (!is_self)
                .then(|| Ulid::from_string("01HQ3Z8Y6V2N4J5K7M8P9R0S1B").unwrap()),
        }
    }

    #[test]
    fn the_card_links_each_account_it_can_and_nothing_it_cannot() {
        let html = card(false, false).render_once().unwrap();

        check!(!html.contains("javascript:"));
        check!(!html.contains(">Website<"));
        check!(html.contains(r#"href="https://www.facebook.com/profile.php?id=12""#));
        check!(html.contains(r#"href="https://x.com/ada_l""#));
        check!(html.contains("X: @ada_l"));
        check!(html.contains(r#"href="https://www.instagram.com/ada.l/""#));
        check!(html.contains("Instagram: @ada.l"));
    }

    #[test]
    fn only_someone_who_accepts_messages_can_be_written_to() {
        check!(
            card(false, false)
                .render_once()
                .unwrap()
                .contains("Send a message")
        );

        let refusing = ProfileCard {
            target_user_id: None,
            ..card(false, false)
        };
        check!(!refusing.render_once().unwrap().contains("Send a message"));
    }

    #[test]
    fn its_own_view_links_to_the_public_profile_and_an_ambassador_to_theirs() {
        let ambassador = card(true, true).render_once().unwrap();
        check!(ambassador.contains(r#"href="/profile/01HQ3Z8Y6V2N4J5K7M8P9R0S1A""#));
        check!(ambassador.contains(r#"href="/ambassador/01HQ3Z8Y6V2N4J5K7M8P9R0S1A""#));

        let member = card(true, false).render_once().unwrap();
        check!(member.contains("View public profile"));
        check!(!member.contains("View ambassador profile"));

        let visitor = card(false, true).render_once().unwrap();
        check!(!visitor.contains("View public profile"));
        check!(!visitor.contains("View ambassador profile"));
    }
}
