DROP INDEX "bookmarks_by_project";
CREATE INDEX "bookmarks_by_project" ON "bookmarks" ("project_id");

DROP INDEX "project_joins_by_project";
CREATE INDEX "project_joins_by_project" ON "project_joins" ("project_id");
