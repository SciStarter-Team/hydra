//! The larger event an event is part of: a campaign, a series, a festival
//! listed on SciStarter, which the event form picks ("Part of a larger
//! event", [`crate::add::related`]). An event can't be part of itself, nor
//! of an event under it, which would make a loop; the events under it
//! ([`below`]) are what the form doesn't offer and refuses, and what the
//! API refuses.

use anyhow::Error;
use common::shared::db;
use ulid::Ulid;

/// The events under the event `event_id`: part of it, or of one under it,
/// however far down.
pub async fn below(event_id: Ulid) -> Result<Vec<Ulid>, Error> {
    let id = event_id.to_string();
    sqlx::query_scalar!(
        r#"WITH RECURSIVE below(id) AS (
               SELECT event_id FROM events WHERE part_of = ?1
               UNION
               SELECT e.event_id FROM events e JOIN below b ON e.part_of = b.id
           )
           SELECT id AS "id!: String" FROM below"#,
        id
    )
    .fetch_all(db())
    .await?
    .into_iter()
    .map(|id| Ok(id.parse()?))
    .collect()
}
