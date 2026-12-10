-- Each project's stats are now as of now (src/project_stats.rs): the
-- snapshot holds everything through its last day, and each request adds
-- what has been logged since, which needs the tables below. Who has joined
-- or said they didn't is read as it stands from the user service, so the
-- snapshot no longer keeps it.

-- Each project's shares to each platform on each of the last 90 days, for
-- the windows ending today to be worked out. Days with none are left out.
CREATE TABLE project_stats_share_days (
    project_id TEXT NOT NULL,
    platform TEXT NOT NULL,
    day TEXT NOT NULL,
    shares INTEGER NOT NULL,
    PRIMARY KEY (project_id, day, platform)
) STRICT;

-- Every signed-in account that clicked through to each project's site by
-- the snapshot's last day, when it first did, and whether it had joined the
-- project or said it didn't when the snapshot was built. A click since
-- counts as a visit only from an account not listed here. Deleted accounts
-- are left out.
CREATE TABLE project_stats_visitors (
    project_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    first_click TEXT NOT NULL,
    answered INTEGER NOT NULL,
    PRIMARY KEY (project_id, user_id)
) STRICT;

CREATE INDEX project_stats_visitors_by_answer ON project_stats_visitors (project_id, answered);

DROP TABLE project_stats_feedback;

-- A project's saves are read as they stand from the user service too.
ALTER TABLE project_stats_days DROP COLUMN saves;

-- The snapshot is rebuilt at once, rather than at the next 2am, to fill the
-- new tables. It now keeps all-time totals alone, of the series it is the
-- record of (views, visits, contributions and shares): a request works out
-- each window ending today from the days.
DELETE FROM project_stats_snapshot;
