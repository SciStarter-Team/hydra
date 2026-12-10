-- Copies of orrery's suggestions (`suggestions/mirror.rs`) sit beside those
-- made here. A copy carries orrery's id and no account, since orrery keeps
-- none with its suggestions; one made here carries its maker's account,
-- and goes with it. Its `kind` and `about` are as orrery's page sent them:
-- a project's or tool's slug where a suggestion made here has the page's
-- id.
--
-- SQLite can't loosen a NOT NULL in place, so the table is rebuilt. Nothing
-- refers to it.
CREATE TABLE "suggestions_rebuilt" (
    "suggestion_id" TEXT PRIMARY KEY NOT NULL,
    "user_id" TEXT REFERENCES "users" ("user_id") ON DELETE CASCADE,
    "orrery_id" INTEGER UNIQUE,
    "when" TEXT NOT NULL,
    "kind" TEXT NOT NULL,
    "about" TEXT NOT NULL,
    "name" TEXT NOT NULL DEFAULT '',
    "email" TEXT NOT NULL DEFAULT '',
    "title" TEXT NOT NULL DEFAULT '',
    "text" TEXT NOT NULL,
    "handled" BOOLEAN NOT NULL DEFAULT 0,
    "staff_notes" TEXT NOT NULL DEFAULT '',
    -- Made here by an account, or copied from orrery: one or the other.
    CHECK (("user_id" IS NULL) <> ("orrery_id" IS NULL))
);

INSERT INTO "suggestions_rebuilt"
    ("suggestion_id", "user_id", "when", "kind", "about", "name", "email", "title", "text",
     "handled", "staff_notes")
SELECT "suggestion_id", "user_id", "when", "kind", "about", "name", "email", "title", "text",
       "handled", "staff_notes"
FROM "suggestions";

DROP TABLE "suggestions";
ALTER TABLE "suggestions_rebuilt" RENAME TO "suggestions";

CREATE INDEX "suggestions_by_handled" ON "suggestions" ("handled", "when");
CREATE INDEX "suggestions_by_user" ON "suggestions" ("user_id");
