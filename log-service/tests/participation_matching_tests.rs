//! The bridge rows orrery's events are matched with (`participation_matching`):
//! the rows a bridge logged for one account and project under its own
//! origin, and nothing orrery filed beside them.

use anyhow::Result;
use assert2::check;
use jiff::Timestamp;
use log_service::database::storage::Database;
use log_service::database::tables::ParticipationRow;
use log_service::participation_matching::{Claim, Group, allocate, bridge_rows};
use tempfile::TempDir;
use tokio::time::{Duration, sleep};

const ADA: &str = "01K000000000000000000USR01";
const BEA: &str = "01K000000000000000000USR02";
const CLOUDS: &str = "01K000000000000000000PRJ01";
const OTHER: &str = "01K000000000000000000PRJ02";

fn row(origin: i16, user: &str, project: &str, when: &str, task: Option<&str>) -> ParticipationRow {
    ParticipationRow {
        origin,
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

fn at(when: &str) -> Timestamp {
    when.parse().unwrap()
}

#[tokio::test]
async fn an_event_is_matched_with_its_accounts_bridge_rows_alone() -> Result<()> {
    let temp_dir = TempDir::new()?;
    let database = Database::new(temp_dir.path().to_string_lossy().to_string()).await?;

    for row in [
        // The bridge's rows for Ada's classifications.
        row(5, ADA, CLOUDS, "2026-04-02T18:20:00.135Z", None),
        row(5, ADA, CLOUDS, "2026-04-02T18:21:00Z", None),
        // orrery's copy, imported beside them, is no bridge row.
        row(
            5,
            ADA,
            CLOUDS,
            "2026-04-02T18:20:00Z",
            Some("Classification / Transcription"),
        ),
        // Nor is anything logged under another origin.
        row(0, ADA, CLOUDS, "2026-04-02T18:22:00Z", None),
        // Nor someone else's, nor another project's.
        row(5, BEA, CLOUDS, "2026-04-02T18:20:00Z", None),
        row(5, ADA, OTHER, "2026-04-02T18:20:00Z", None),
    ] {
        database.participation.insert(row).await?;
    }

    // Writes land in the WAL; give them a moment to be readable.
    sleep(Duration::from_millis(100)).await;

    let group = Group {
        user_id: ADA.into(),
        entity_id: CLOUDS.into(),
        origin: 5,
    };

    let mut rows = bridge_rows(&database, &group).await?;
    rows.sort();
    check!(rows == vec![at("2026-04-02T18:20:00.135Z"), at("2026-04-02T18:21:00Z")]);

    // orrery folded three classifications into its event, and the bridge
    // logged two of them: one is left to import.
    let claim = Claim {
        source_id: 1,
        when: at("2026-04-02T18:20:00Z"),
        repetitions: 3,
    };
    check!(allocate(&[claim], &rows)[&1] == 2);

    Ok(())
}

#[tokio::test]
async fn a_group_that_is_not_ulids_is_refused() -> Result<()> {
    let temp_dir = TempDir::new()?;
    let database = Database::new(temp_dir.path().to_string_lossy().to_string()).await?;

    let group = Group {
        user_id: "x' OR '1'='1".into(),
        entity_id: CLOUDS.into(),
        origin: 5,
    };

    check!(bridge_rows(&database, &group).await.is_err());
    Ok(())
}
