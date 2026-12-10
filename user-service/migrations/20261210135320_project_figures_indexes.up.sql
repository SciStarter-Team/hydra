-- A project's saves and joins are counted as they stand for its stats page
-- (`user.stats.project`), all told and by day, so each per-project index
-- also holds the day, and a count reads the index alone.
DROP INDEX "bookmarks_by_project";
CREATE INDEX "bookmarks_by_project" ON "bookmarks" ("project_id", "created");

DROP INDEX "project_joins_by_project";
CREATE INDEX "project_joins_by_project" ON "project_joins" ("project_id", "when");
