//! What a project's visitor has done there, and so what its page offers
//! them: the panel's actions ([`Actions`]), as orrery's project page has
//! them (src/project/visitor.rs there) for each flavour of project and each
//! kind of visitor.
//!
//! Following a link to the project's website doesn't join it here, as it
//! does on orrery: a visitor joins by saying so, by connecting their account
//! on the project's platform, or by being credited with a contribution
//! (`JoinSource`).

use anyhow::Error;
use common::{
    message::user::{
        BasicInfo, BookmarkCheckRequest, BookmarkCheckResponse, ProjectJoinCheckRequest,
        ProjectJoinCheckResponse,
    },
    service::request,
    shared::db,
};
use ulid::Ulid;

use super::detail::{Flavour, ProjectDetail};
use crate::entity_list::EntityList;

/// Where the visitor stands with the project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    SignedOut,
    NotJoined,
    Joined,
}

/// The project's likes, and whether the visitor likes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Likes {
    pub count: i64,
    pub liked: bool,
}

/// One of the visitor's lists, and whether the project is on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListEntry {
    pub list_id: Ulid,
    pub name: String,

    /// The project's entry on the list, when it's on it.
    pub entry_id: Option<Ulid>,
}

impl ListEntry {
    pub fn marked(&self) -> bool {
        self.entry_id.is_some()
    }
}

/// What the visitor has done there.
#[derive(Debug, Clone)]
pub struct Visitor {
    pub standing: Standing,
    pub likes: Likes,

    /// Whether they saved the page.
    pub saved: bool,

    /// Their lists, which they own or help keep, oldest first; none for a
    /// visitor signed out.
    pub lists: Vec<ListEntry>,

    /// Their username on the project's platform, once they've connected
    /// it.
    pub platform_username: Option<String>,
}

impl Visitor {
    /// What `user` has done at `project`.
    pub async fn of(user: Option<&BasicInfo>, project: &ProjectDetail) -> Result<Visitor, Error> {
        let (count, liked) = crate::component::detail_page::likes(project.project_id, user).await?;
        let likes = Likes { count, liked };
        let Some(user) = user else {
            return Ok(Visitor {
                standing: Standing::SignedOut,
                likes,
                saved: false,
                lists: Vec::new(),
                platform_username: None,
            });
        };

        let id = project.project_id.to_string();
        let (joined, saved, lists, platform_username) = tokio::try_join!(
            async {
                let reply: ProjectJoinCheckResponse = request(
                    "user.joins.check",
                    ProjectJoinCheckRequest {
                        user_id: user.user_id,
                        project_id: id.clone(),
                    },
                )
                .await?;
                Ok::<_, Error>(reply.has_joined)
            },
            async {
                let reply: BookmarkCheckResponse = request(
                    "user.bookmarks.check",
                    BookmarkCheckRequest {
                        user_id: user.user_id,
                        project_id: id.clone(),
                    },
                )
                .await?;
                Ok::<_, Error>(reply.has_bookmark)
            },
            lists(user.user_id, &project.slug),
            async {
                match project.platform {
                    Some(platform) => Ok(Some(
                        crate::component::detail_page::saved_platform_username(
                            user.user_id,
                            platform,
                        )
                        .await?,
                    )),
                    None => Ok::<_, Error>(None),
                }
            },
        )?;

        Ok(Visitor {
            standing: if joined {
                Standing::Joined
            } else {
                Standing::NotJoined
            },
            likes,
            saved,
            lists,
            platform_username: platform_username.filter(|name| !name.trim().is_empty()),
        })
    }

    pub fn signed_in(&self) -> bool {
        self.standing != Standing::SignedOut
    }

    /// Whether they saved the page, or can't, not being signed in.
    pub fn save_state(&self) -> crate::component::detail_page::SaveState {
        crate::component::detail_page::SaveState::of(self.signed_in(), self.saved)
    }

    /// Whether their account on the project's platform is connected.
    pub fn platform_connected(&self) -> bool {
        self.platform_username.is_some()
    }
}

/// The lists `user` owns or helps keep, oldest first, as orrery's page
/// lists them, each with the entry of the page `slug` on it, if it's on it.
pub async fn lists(user: Ulid, slug: &str) -> Result<Vec<ListEntry>, Error> {
    let mut lists = EntityList::get_user_lists(user).await?;
    lists.sort_by_key(|list| {
        (
            list.created_at.parse::<jiff::Timestamp>().ok(),
            list.list_id,
        )
    });
    let ids: Vec<String> = lists.iter().map(|list| list.list_id.to_string()).collect();
    let ids = serde_json::to_string(&ids)?;
    let entries = sqlx::query!(
        r#"SELECT list_id AS "list_id!", entry_id AS "entry_id!"
           FROM entity_list_entries
           WHERE entity_slug = ? AND list_id IN (SELECT value FROM json_each(?))"#,
        slug,
        ids
    )
    .fetch_all(db())
    .await?;

    Ok(lists
        .into_iter()
        .map(|list| {
            let id = list.list_id.to_string();
            ListEntry {
                entry_id: entries
                    .iter()
                    .find(|entry| entry.list_id == id)
                    .and_then(|entry| entry.entry_id.parse().ok()),
                list_id: list.list_id,
                name: list.name,
            }
        })
        .collect())
}

/// Something the panel offers to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Go to its open form.
    Participate { href: String },

    /// Go to its website.
    Visit { href: String },

    /// Ask a visitor who isn't signed in, before they go to its website,
    /// whether they'd sign up to be credited.
    VisitPrompt { href: String },

    /// Go to its website to take part, once the visitor's account on its
    /// platform is connected.
    Start { href: String },

    /// Go to the visitor's dashboard.
    Dashboard,
}

impl Action {
    /// The project's website, when the action goes there.
    pub fn website(&self) -> Option<&str> {
        match self {
            Action::Visit { href } | Action::VisitPrompt { href } | Action::Start { href } => {
                Some(href)
            }
            Action::Participate { .. } | Action::Dashboard => None,
        }
    }
}

/// What the visitor says they've done: joined the project, or taken part
/// in it (for a project whose options make taking part a click), as
/// orrery's page offers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TookPart {
    Joined,
    Participated,
}

impl TookPart {
    pub fn of(project: &ProjectDetail) -> TookPart {
        if project.click_is_participation {
            TookPart::Participated
        } else {
            TookPart::Joined
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TookPart::Joined => "I have already joined this project, add to my dashboard",
            TookPart::Participated => "I participated in this project.",
        }
    }

    /// What the panel says once they have.
    pub fn thanks(self) -> &'static str {
        match self {
            TookPart::Joined => "Added to your dashboard",
            TookPart::Participated => "Congratulations!",
        }
    }
}

/// What the panel offers a visitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actions {
    /// The button.
    pub primary: Option<Action>,

    /// Links after it.
    pub others: Vec<Action>,

    /// Saving and sharing, which a project not yet published offers neither
    /// of, since nobody else can see it yet.
    pub save: bool,
    pub share: bool,
    pub message: bool,

    /// What the visitor is offered to say they've done, if anything.
    pub took_part: Option<TookPart>,

    /// Whether to say they've joined.
    pub joined: bool,
}

impl Actions {
    /// What the panel offers `visitor` at `project`: orrery's button sets,
    /// which turn on how the project is taken part in
    /// ([`ProjectDetail::flavour`]) and where the visitor stands, with the
    /// project's website first once their account on its platform is
    /// connected, as the design has it.
    pub fn of(project: &ProjectDetail, visitor: &Visitor) -> Actions {
        let standing = visitor.standing;
        let joined = standing == Standing::Joined;
        let signed_in = standing != Standing::SignedOut;
        let visit = || project.url.clone().map(|href| Action::Visit { href });
        let published = project.publish_status.is_published();

        let mut actions = Actions {
            primary: None,
            others: Vec::new(),
            save: published && !joined,
            share: published,
            message: signed_in,
            took_part: None,
            joined,
        };

        match project.flavour() {
            Flavour::Hosted => {
                actions.primary = project.form.as_ref().map(|form| Action::Participate {
                    href: form.href.clone(),
                });
            }
            Flavour::UnderConstruction => {
                if joined {
                    actions.primary = Some(Action::Dashboard);
                } else if signed_in {
                    actions.took_part = Some(TookPart::of(project));
                }
            }
            Flavour::OffSite => match standing {
                Standing::SignedOut => {
                    actions.primary = project.url.clone().map(|href| Action::VisitPrompt { href });
                }
                Standing::NotJoined => {
                    actions.primary = visit();
                    actions.took_part = Some(TookPart::of(project));
                }
                Standing::Joined => actions.primary = visit(),
            },
        }

        if joined && actions.primary != Some(Action::Dashboard) {
            actions.others.push(Action::Dashboard);
        }

        // Once their platform account is connected, the button starts them
        // on the project, and what it offered moves to the links.
        let connected = project.platform.is_some() && visitor.platform_connected();
        if let (true, Some(href)) = (connected, project.url.clone()) {
            if let Some(displaced) = actions.primary.take() {
                actions.others.insert(0, displaced);
            }
            actions.primary = Some(Action::Start { href });
        }

        actions
    }

    /// Where the "You are about to leave SciStarter" dialog goes on to, when
    /// an action asks it first.
    pub fn leaving(&self) -> Option<&str> {
        self.primary
            .iter()
            .chain(self.others.iter())
            .find_map(|action| match action {
                Action::VisitPrompt { href } => Some(href.as_str()),
                _ => None,
            })
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::project::{
        ProjectStatus,
        detail::tests::{hosted_form, inspector},
    };

    fn visitor(standing: Standing) -> Visitor {
        Visitor {
            standing,
            likes: Likes {
                count: 43,
                liked: false,
            },
            saved: false,
            lists: Vec::new(),
            platform_username: None,
        }
    }

    fn website() -> String {
        "https://www.zooniverse.org/projects/inspector".into()
    }

    #[test]
    fn an_off_site_project_is_visited_and_a_visitor_signed_out_is_asked_first() {
        let project = inspector();

        let signed_out = Actions::of(&project, &visitor(Standing::SignedOut));
        check!(signed_out.primary == Some(Action::VisitPrompt { href: website() }));
        check!(signed_out.leaving() == Some(website().as_str()));
        check!(signed_out.save);
        check!(!signed_out.message);
        check!(signed_out.took_part.is_none());

        let not_joined = Actions::of(&project, &visitor(Standing::NotJoined));
        check!(not_joined.primary == Some(Action::Visit { href: website() }));
        check!(not_joined.message);
        check!(not_joined.took_part == Some(TookPart::Joined));
        check!(not_joined.leaving() == None);

        let joined = Actions::of(&project, &visitor(Standing::Joined));
        check!(joined.primary == Some(Action::Visit { href: website() }));
        check!(joined.others == vec![Action::Dashboard]);
        check!(!joined.save);
        check!(joined.joined);
    }

    /// A project not yet published can't be saved or shared, since nobody
    /// else can see it yet; it can still be messaged.
    #[test]
    fn a_project_not_yet_published_is_neither_saved_nor_shared() {
        let mut project = inspector();
        check!(Actions::of(&project, &visitor(Standing::NotJoined)).share);
        project.publish_status = crate::component::detail_page::PublishStatus::NotYetPublished;
        let actions = Actions::of(&project, &visitor(Standing::NotJoined));
        check!(!actions.save);
        check!(!actions.share);
        check!(actions.message);
    }

    #[test]
    fn a_project_whose_taking_part_is_a_click_offers_to_say_you_did() {
        let mut project = inspector();
        project.click_is_participation = true;

        let actions = Actions::of(&project, &visitor(Standing::NotJoined));
        check!(actions.took_part == Some(TookPart::Participated));
        check!(TookPart::Participated.label() == "I participated in this project.");
        check!(TookPart::Participated.thanks() == "Congratulations!");
    }

    #[test]
    fn anyone_signed_in_may_message_the_project_and_no_one_signed_out() {
        check!(Actions::of(&inspector(), &visitor(Standing::NotJoined)).message);
        check!(!Actions::of(&inspector(), &visitor(Standing::SignedOut)).message);
    }

    #[test]
    fn a_connected_platform_account_starts_the_project() {
        let project = inspector();
        let mut connected = visitor(Standing::NotJoined);
        connected.platform_username = Some("stargazer".into());

        let actions = Actions::of(&project, &connected);
        check!(actions.primary == Some(Action::Start { href: website() }));
        check!(actions.others == vec![Action::Visit { href: website() }]);
    }

    #[test]
    fn a_hosted_project_offers_its_form() {
        let mut project = inspector();
        project.platform = None;
        project.form = Some(hosted_form());

        for standing in [Standing::SignedOut, Standing::NotJoined] {
            let actions = Actions::of(&project, &visitor(standing));
            check!(
                actions.primary
                    == Some(Action::Participate {
                        href: "/form/inspector".into()
                    })
            );
            check!(actions.took_part.is_none());
        }
    }

    #[test]
    fn a_project_under_construction_offers_no_way_in_yet() {
        let mut project = inspector();
        project.platform = None;
        project.status = ProjectStatus::Pending;

        let not_joined = Actions::of(&project, &visitor(Standing::NotJoined));
        check!(not_joined.primary == None);
        check!(not_joined.took_part == Some(TookPart::Joined));

        let joined = Actions::of(&project, &visitor(Standing::Joined));
        check!(joined.primary == Some(Action::Dashboard));
        check!(joined.others.is_empty());
    }
}
