-- Edits members suggest to a page they can't edit themselves, for staff to
-- read and act on (orrery's frontend_suggestion). `kind` is what the page is
-- (`SuggestionKind`), `about` its id. The name and address are as the member
-- gave them with the suggestion, `title` the dialog it was written in. Staff
-- mark one `handled` once it's dealt with, with notes of their own.
CREATE TABLE "suggestions" (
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

CREATE INDEX "suggestions_by_handled" ON "suggestions" ("handled", "when");
CREATE INDEX "suggestions_by_user" ON "suggestions" ("user_id");
