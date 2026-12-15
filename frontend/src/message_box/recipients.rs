//! Who is emailed when a message arrives in a project's or an event's box:
//! `frontend.entity.mailbox`, which forum-service asks when it delivers one.

use anyhow::Error;
use async_nats::service::Request;
use common::{
    email::{addresses_in, project_notice_account, project_notice_address},
    message::{
        dashboard::{EntityMailbox, EntitySummaryKind},
        email::EmailRecipient,
    },
    shared::db,
};
use sqlx::SqlitePool;
use ulid::Ulid;

use crate::{
    contact::{ContactRole, contact_email},
    dashboard::entity_summary,
    edit_access::{self, Page},
};

/// NATS `frontend.entity.mailbox` endpoint: the message box of the project or
/// event whose id (sent as its string form) is asked for, or `None` when the
/// id is neither's.
pub async fn mailbox(req: &Request) -> Result<Option<EntityMailbox>, Error> {
    let id: String = flexbuffers::from_slice(&req.message.payload)?;
    let Some(summary) = entity_summary::lookup_batch(&[id])
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let page = match summary.kind {
        EntitySummaryKind::Project => Page::Project(summary.id),
        EntitySummaryKind::Event => Page::Event(summary.id),
    };

    Ok(Some(EntityMailbox {
        path: super::inbox_from_page(&summary.page_path()),
        recipients: Told::of(db(), page).await?.recipients().await,
        name: summary.name,
    }))
}

/// Who a page's messages are told to.
#[derive(Debug, PartialEq, Eq)]
enum Told {
    /// The addresses a project gives.
    Addresses(Vec<String>),

    /// The accounts that manage the page.
    Managers(Vec<Ulid>),
}

impl Told {
    /// A project's messages are told to its notification email, or else to its
    /// contact person, or else to the accounts that manage it; an event's, to
    /// the accounts that manage it. Orrery's rule
    /// (`MessageBox.notification_addresses`).
    async fn of(pool: &SqlitePool, page: Page) -> Result<Told, Error> {
        if let Page::Project(project_id) = page {
            for role in [ContactRole::Notification, ContactRole::ContactPerson] {
                let addresses = addresses_in(&contact_email(pool, project_id, role).await?);
                if !addresses.is_empty() {
                    return Ok(Told::Addresses(addresses));
                }
            }
        }

        Ok(Told::Managers(edit_access::managers(pool, page).await?))
    }

    /// How each is reached, once apiece. Mail to a page's box is a project
    /// notice, so what would go to the general inbox goes to the projects
    /// inbox.
    async fn recipients(self) -> Vec<EmailRecipient> {
        let mut recipients = Vec::new();
        let mut reach = |recipient| {
            if !recipients.contains(&recipient) {
                recipients.push(recipient);
            }
        };

        match self {
            Told::Addresses(addresses) => {
                for address in &addresses {
                    reach(EmailRecipient::Email(
                        project_notice_address(address).to_string(),
                    ));
                }
            }
            Told::Managers(managers) => {
                for manager in managers {
                    reach(project_notice_account(manager).await);
                }
            }
        }

        recipients
    }
}

#[cfg(test)]
mod tests {
    use assert2::check;

    use super::*;
    use crate::search::fixtures::{add_event, add_project};

    const PAGE: &str = "01HZZZZZZZZZZZZZZZZZZZPAGE";
    const CREATOR: &str = "01HZZZZZZZZZZZZZZZZZCREAT0";
    const HELPER: &str = "01HZZZZZZZZZZZZZZZZZHE1PER";

    fn id(text: &str) -> Ulid {
        text.parse().unwrap()
    }

    /// Who is told of a message to a project made by `CREATOR` and edited by
    /// `HELPER`, which gives the addresses given.
    async fn told(notification: &str, contact: &str) -> Told {
        let pool = crate::test_db::database(None).await;
        add_project(
            &pool,
            PAGE,
            "Bee Count",
            &format!("page_creator_id = '{CREATOR}'"),
        )
        .await;
        sqlx::query("INSERT INTO project_page_editors (project_id, user_id) VALUES (?, ?)")
            .bind(PAGE)
            .bind(HELPER)
            .execute(&pool)
            .await
            .unwrap();
        for (role, email) in [
            (ContactRole::ContactPerson, contact),
            (ContactRole::Manager, "manager@example.org"),
            (ContactRole::Notification, notification),
        ] {
            sqlx::query(
                "INSERT INTO project_contacts (contact_id, project_id, role, email) \
                 VALUES (?, ?, ?, ?)",
            )
            .bind(Ulid::new().to_string())
            .bind(PAGE)
            .bind(role)
            .bind(email)
            .execute(&pool)
            .await
            .unwrap();
        }
        Told::of(&pool, Page::Project(id(PAGE))).await.unwrap()
    }

    fn addresses(addresses: &[&str]) -> Told {
        Told::Addresses(addresses.iter().map(|a| a.to_string()).collect())
    }

    #[tokio::test]
    async fn the_notification_email_is_told_instead_of_the_contact_person() {
        check!(
            told("team@example.org", "contact@example.org").await
                == addresses(&["team@example.org"])
        );
    }

    #[tokio::test]
    async fn the_contact_person_is_told_before_the_managers() {
        for notification in ["", "N/A"] {
            check!(
                told(notification, " contact@example.org ").await
                    == addresses(&["contact@example.org"])
            );
        }
    }

    #[tokio::test]
    async fn every_address_given_is_told() {
        check!(
            told("", "one@example.org; two@example.org").await
                == addresses(&["one@example.org", "two@example.org"])
        );
    }

    #[tokio::test]
    async fn the_managers_are_told_when_no_address_is_given() {
        for contact in ["", "N/A", "jana newman@example.org"] {
            check!(told("", contact).await == Told::Managers(vec![id(CREATOR), id(HELPER)]));
        }
    }

    #[tokio::test]
    async fn an_events_managers_are_told() {
        let pool = crate::test_db::database(None).await;
        add_event(
            &pool,
            PAGE,
            "Bioblitz",
            1,
            &format!("page_creator_id = '{CREATOR}'"),
        )
        .await;
        // Its creator is named as an editor too.
        for user in [CREATOR, HELPER] {
            sqlx::query("INSERT INTO event_page_editors (event_id, user_id) VALUES (?, ?)")
                .bind(PAGE)
                .bind(user)
                .execute(&pool)
                .await
                .unwrap();
        }

        check!(
            Told::of(&pool, Page::Event(id(PAGE))).await.unwrap()
                == Told::Managers(vec![id(CREATOR), id(HELPER)])
        );
    }

    #[tokio::test]
    async fn a_page_nobody_manages_tells_nobody() {
        let pool = crate::test_db::database(None).await;
        add_event(&pool, PAGE, "Bioblitz", 1, "").await;

        check!(Told::of(&pool, Page::Event(id(PAGE))).await.unwrap() == Told::Managers(Vec::new()));
    }

    #[tokio::test]
    async fn the_general_inbox_is_reached_once_at_the_projects_inbox() {
        let told = addresses(&[
            "info@scistarter.org",
            "projects@scistarter.org",
            "team@example.org",
        ]);

        check!(
            told.recipients().await
                == ["projects@scistarter.org", "team@example.org"]
                    .map(|address| EmailRecipient::Email(address.to_string()))
        );
    }
}
