-- Who went to a project's site and said they didn't join it, and why: one of
-- the reasons the dashboard offers, by its code (`project_stats::Reason`), or
-- their own words. The rest of what orrery's joins record: a join is in
-- `project_joins`, and a click through is in the log service's log.
--
-- As with joins, `legacy_orrery` is orrery's copy, which follows orrery's
-- `Join` row while it says "did not participate" (kind 2), and `explicit` is
-- an answer given here, which orrery's copy never replaces. A join replaces
-- a decline: hydra's any, orrery's only orrery's.
CREATE TABLE "project_declines" (
    "user_id" TEXT NOT NULL,
    "project_id" TEXT NOT NULL,
    "when" TEXT NOT NULL,
    "reason" TEXT NOT NULL,
    "source" TEXT NOT NULL CHECK ("source" IN ('legacy_orrery', 'explicit')),
    PRIMARY KEY ("user_id", "project_id"),
    FOREIGN KEY ("user_id") REFERENCES "users" ("user_id") ON DELETE CASCADE
);

CREATE INDEX "project_declines_by_project" ON "project_declines" ("project_id", "when");

-- The join sync has walked past every decline orrery holds without keeping
-- it, so it starts again from the beginning of orrery's history. Its copies
-- of joins are upserted, so walking them again changes nothing.
DELETE FROM "misc" WHERE "key" IN ('join-sync-bookmark', 'join-sync-last-id');
