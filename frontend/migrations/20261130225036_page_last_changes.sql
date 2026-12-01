-- When each project and event was last really updated: the latest
-- PageChange the activity log holds against it, copied here so that a search
-- can order by it. Derived, never authored: page_change::refresh_page_last_changes
-- replaces the whole table from the log, and a page with no change logged
-- has no row. It takes over from project_last_changes, which held projects
-- alone, so that the finder can order projects and events together.
CREATE TABLE page_last_changes (
    "target_id" TEXT PRIMARY KEY NOT NULL,
    "changed" TEXT NOT NULL
);

INSERT INTO page_last_changes ("target_id", "changed")
SELECT "project_id", "changed" FROM project_last_changes;

DROP TABLE project_last_changes;
