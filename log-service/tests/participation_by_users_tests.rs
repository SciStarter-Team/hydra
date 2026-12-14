//! Participation counted per person and project (`log.participation_by_users`),
//! and per day too, without the records that report joining, as the SSA
//! progress report counts contributions.

use anyhow::Result;
use assert2::check;
use common::message::log::ParticipationByUsersRequest;
use log_service::analytics::get_participation_by_users;
use log_service::database::storage::Database;
use log_service::database::tables::ParticipationRow;
use std::sync::Arc;
use tempfile::TempDir;
use tokio::time::{Duration, sleep};

const ADA: &str = "01K000000000000000000USR01";
const BEA: &str = "01K000000000000000000USR02";
const CLOUDS: &str = "01K000000000000000000PRJ01";
const OTHER: &str = "01K000000000000000000PRJ02";

fn row(user: &str, project: &str, when: &str, task: Option<&str>) -> ParticipationRow {
    ParticipationRow {
        origin: 0,
        when: when.into(),
        duration: 1.0,
        where_point: None,
        magnitude: 1,
        authenticated: true,
        extra: String::new(),
        fidelity: 0.5,
        entity_id: project.into(),
        user_id: Some(user.into()),
        task_name: task.map(str::to_string),
    }
}

async fn database() -> Result<(TempDir, Arc<Database>)> {
    let temp_dir = TempDir::new()?;
    let database = Arc::new(Database::new(temp_dir.path().to_string_lossy().to_string()).await?);

    for row in [
        // Two on one day in UTC, one written with an offset that puts it on
        // the next.
        row(ADA, CLOUDS, "2026-07-31T10:00:00Z", Some("Observation")),
        row(ADA, CLOUDS, "2026-07-31T23:30:00.5Z", None),
        row(
            ADA,
            CLOUDS,
            "2026-07-31T20:01:45-04:00",
            Some("Observation"),
        ),
        // Joining is no contribution, under either name for it.
        row(ADA, CLOUDS, "2026-07-31T09:00:00Z", Some("signup")),
        row(
            ADA,
            CLOUDS,
            "2026-07-31T09:00:00Z",
            Some("Joined the project"),
        ),
        // A moment no timestamp holds is dated as written.
        row(BEA, CLOUDS, "0002-12-04T00:00:00Z", None),
        // A project not asked about.
        row(BEA, OTHER, "2026-07-31T10:00:00Z", None),
    ] {
        database.participation.insert(row).await?;
    }

    // Writes land in the WAL; give them a moment to be readable.
    sleep(Duration::from_millis(100)).await;

    Ok((temp_dir, database))
}

fn request(by_day: bool, contributions_only: bool) -> ParticipationByUsersRequest {
    ParticipationByUsersRequest {
        user_ids: vec![ADA.into(), BEA.into()],
        project_ids: vec![CLOUDS.into()],
        by_day,
        contributions_only,
    }
}

#[tokio::test]
async fn contributions_are_counted_by_their_day_in_utc_without_joins() -> Result<()> {
    let (_dir, database) = database().await?;

    let response = get_participation_by_users(database, request(true, true)).await?;
    let mut counted: Vec<(String, Option<String>, i64)> = response
        .entries
        .into_iter()
        .map(|entry| {
            check!(entry.project_id == CLOUDS);
            (entry.user_id, entry.day, entry.count)
        })
        .collect();
    counted.sort();

    check!(
        counted
            == [
                (ADA.to_string(), Some("2026-07-31".to_string()), 2),
                (ADA.to_string(), Some("2026-08-01".to_string()), 1),
                (BEA.to_string(), Some("0002-12-04".to_string()), 1),
            ]
    );
    Ok(())
}

#[tokio::test]
async fn without_options_every_record_is_counted_once_per_pair() -> Result<()> {
    let (_dir, database) = database().await?;

    let response = get_participation_by_users(database, request(false, false)).await?;
    let mut counted: Vec<(String, Option<String>, i64)> = response
        .entries
        .into_iter()
        .map(|entry| (entry.user_id, entry.day, entry.count))
        .collect();
    counted.sort();

    check!(counted == [(ADA.to_string(), None, 5), (BEA.to_string(), None, 1)]);
    Ok(())
}
