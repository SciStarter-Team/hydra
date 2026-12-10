-- The copies of orrery's suggestions go: without an account, they have no
-- place in the table as it was.
CREATE TABLE "suggestions_rebuilt" (
    "suggestion_id" TEXT PRIMARY KEY NOT NULL,
    "user_id" TEXT NOT NULL REFERENCES "users" ("user_id") ON DELETE CASCADE,
    "when" TEXT NOT NULL,
    "kind" TEXT NOT NULL,
    "about" TEXT NOT NULL,
    "name" TEXT NOT NULL DEFAULT '',
    "email" TEXT NOT NULL DEFAULT '',
    "title" TEXT NOT NULL DEFAULT '',
    "text" TEXT NOT NULL,
    "handled" BOOLEAN NOT NULL DEFAULT 0,
    "staff_notes" TEXT NOT NULL DEFAULT ''
);

INSERT INTO "suggestions_rebuilt"
    ("suggestion_id", "user_id", "when", "kind", "about", "name", "email", "title", "text",
     "handled", "staff_notes")
SELECT "suggestion_id", "user_id", "when", "kind", "about", "name", "email", "title", "text",
       "handled", "staff_notes"
FROM "suggestions"
WHERE "user_id" IS NOT NULL;

DROP TABLE "suggestions";
ALTER TABLE "suggestions_rebuilt" RENAME TO "suggestions";

CREATE INDEX "suggestions_by_handled" ON "suggestions" ("handled", "when");
CREATE INDEX "suggestions_by_user" ON "suggestions" ("user_id");
-- The cursor of the sync that made the copies.
DELETE FROM "misc" WHERE "key" IN ('suggestion-sync-changed', 'suggestion-sync-id');
