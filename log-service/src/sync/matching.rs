//! The events of orrery's being matched with a bridge's rows, as one
//! participation pass sees them; see `participation_matching`.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use jiff::Timestamp;
use log_service::database::Database;
use log_service::participation_matching::{self, Claim, Group};

pub(super) struct Matcher<'a> {
    database: &'a Database,
    /// The events being matched, by id.
    matched: HashSet<i32>,
    /// The times of each group's bridge rows, read once a pass. Rows are
    /// matched only from before the bridge could be relied on, long since
    /// read, so they don't change under it.
    rows: HashMap<Group, Vec<Timestamp>>,
}

impl<'a> Matcher<'a> {
    pub async fn load(database: &'a Database) -> Result<Matcher<'a>> {
        Ok(Matcher {
            database,
            matched: participation_matching::matched_ids().await?,
            rows: HashMap::new(),
        })
    }

    pub fn was_matched(&self, source_id: i32) -> bool {
        self.matched.contains(&source_id)
    }

    /// Match `claim` in `group`, and say which group it left, if it was
    /// matched in another.
    pub async fn place(&mut self, group: &Group, claim: Claim) -> Result<Option<Group>> {
        let before = self.group_of(claim.source_id).await?;
        participation_matching::place(group, claim).await?;
        self.matched.insert(claim.source_id);

        Ok(before.filter(|before| before != group))
    }

    /// Stop matching event `source_id`, and say which group it left, if it
    /// was matched.
    pub async fn leave(&mut self, source_id: i32) -> Result<Option<Group>> {
        let before = self.group_of(source_id).await?;

        if before.is_some() {
            participation_matching::remove(source_id).await?;
            self.matched.remove(&source_id);
        }

        Ok(before)
    }

    /// The events matched in `group`, with how many of each one's
    /// repetitions its bridge rows account for.
    pub async fn allocation(&mut self, group: &Group) -> Result<(Vec<Claim>, HashMap<i32, u32>)> {
        let claims = participation_matching::claims(group).await?;

        if !self.rows.contains_key(group) {
            let rows = participation_matching::bridge_rows(self.database, group).await?;
            self.rows.insert(group.clone(), rows);
        }

        let allocation = participation_matching::allocate(&claims, &self.rows[group]);
        Ok((claims, allocation))
    }

    async fn group_of(&self, source_id: i32) -> Result<Option<Group>> {
        if !self.was_matched(source_id) {
            return Ok(None);
        }

        participation_matching::group_of(source_id).await
    }
}
