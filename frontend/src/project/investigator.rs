use anyhow::Error;
use common::shared::db;
use ulid::Ulid;

use crate::peering::LoadStorePeered;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectInvestigator {
    pub investigator_id: Ulid,
    pub entity_id: Ulid,
    pub name: String,
    pub affiliation: String,
    pub sort_order: i32,

    /// orrery's id for it, which the sync finds it by; none for one made
    /// here. Absent from peers that predate it.
    #[serde(default)]
    pub orrery_id: Option<i64>,
}

struct ProjectInvestigatorDB {
    investigator_id: String,
    entity_id: String,
    name: String,
    affiliation: String,
    sort_order: i64,
    orrery_id: Option<i64>,
}

impl TryFrom<ProjectInvestigatorDB> for ProjectInvestigator {
    type Error = anyhow::Error;

    fn try_from(value: ProjectInvestigatorDB) -> Result<Self, Self::Error> {
        Ok(ProjectInvestigator {
            investigator_id: value.investigator_id.parse()?,
            entity_id: value.entity_id.parse()?,
            name: value.name,
            affiliation: value.affiliation,
            sort_order: value.sort_order as i32,
            orrery_id: value.orrery_id,
        })
    }
}

impl ProjectInvestigator {
    pub async fn get_for_entity(entity_id: Ulid) -> Result<Vec<ProjectInvestigator>, Error> {
        let entity_id_str = entity_id.to_string();
        let items = sqlx::query_as!(
            ProjectInvestigatorDB,
            r#"SELECT investigator_id, entity_id, name, affiliation, sort_order, orrery_id
               FROM project_investigators
               WHERE entity_id = ?
               ORDER BY sort_order ASC"#,
            entity_id_str,
        )
        .fetch_all(db())
        .await?;

        items
            .into_iter()
            .map(|row| row.try_into())
            .collect::<Result<Vec<_>, _>>()
    }
}

impl ProjectInvestigator {
    /// The id of the investigator the sync is sending as orrery's
    /// `orrery_id`: the one already held under that id, or else one of the
    /// same project held without an id that says the same, as the sync
    /// stored them before it kept orrery's ids; `None` for one not yet held.
    pub async fn synced_id(&self, orrery_id: i64) -> Result<Option<Ulid>, Error> {
        let entity_id = self.entity_id.to_string();
        let found = sqlx::query_scalar!(
            r#"SELECT investigator_id AS "investigator_id!" FROM project_investigators
               WHERE orrery_id = ?1
                  OR (orrery_id IS NULL AND entity_id = ?2 AND name = ?3
                      AND affiliation = ?4)
               ORDER BY orrery_id IS NULL, investigator_id
               LIMIT 1"#,
            orrery_id,
            entity_id,
            self.name,
            self.affiliation,
        )
        .fetch_optional(db())
        .await?;
        Ok(found.map(|id| id.parse()).transpose()?)
    }

    /// Give `entity_id` just `investigators`, in their order, in place of
    /// those it had, as orrery's `Investigator.replace_for` does.
    pub async fn replace_for(
        entity_id: Ulid,
        investigators: Vec<ProjectInvestigator>,
    ) -> Result<(), Error> {
        for held in ProjectInvestigator::get_for_entity(entity_id).await? {
            ProjectInvestigator::delete(held.investigator_id).await?;
        }
        for (position, investigator) in investigators.into_iter().enumerate() {
            ProjectInvestigator {
                entity_id,
                sort_order: position as i32,
                ..investigator
            }
            .store()
            .await?;
        }
        Ok(())
    }
}

impl LoadStorePeered for ProjectInvestigator {
    type DatabaseKey = Ulid;

    const GROUP: &str = "project-investigator";

    #[tracing::instrument]
    async fn read_from_database(investigator_id: Self::DatabaseKey) -> Result<Self, Error> {
        let investigator_id_str = investigator_id.to_string();
        Ok(sqlx::query_as!(
            ProjectInvestigatorDB,
            r#"SELECT investigator_id, entity_id, name, affiliation, sort_order, orrery_id
               FROM project_investigators
               WHERE investigator_id = ?"#,
            investigator_id_str,
        )
        .fetch_one(db())
        .await?
        .try_into()?)
    }

    #[tracing::instrument]
    async fn save_to_database(&self) -> Result<(), Error> {
        let investigator_id_str = self.investigator_id.to_string();
        let entity_id_str = self.entity_id.to_string();
        let sort_order_i64 = self.sort_order as i64;

        sqlx::query!(
            r#"INSERT INTO project_investigators (
                 investigator_id, entity_id, name, affiliation, sort_order, orrery_id
               )
               VALUES (?, ?, ?, ?, ?, ?)
               ON CONFLICT (investigator_id) DO UPDATE SET
                 entity_id = excluded.entity_id,
                 name = excluded.name,
                 affiliation = excluded.affiliation,
                 sort_order = excluded.sort_order,
                 orrery_id = excluded.orrery_id"#,
            investigator_id_str,
            entity_id_str,
            self.name,
            self.affiliation,
            sort_order_i64,
            self.orrery_id,
        )
        .execute(db())
        .await?;

        Ok(())
    }

    #[tracing::instrument]
    async fn delete_from_database(investigator_id: Self::DatabaseKey) -> Result<(), Error> {
        let investigator_id_str = investigator_id.to_string();
        sqlx::query!(
            r#"DELETE FROM project_investigators WHERE investigator_id = ?"#,
            investigator_id_str
        )
        .execute(db())
        .await?;
        Ok(())
    }
}
