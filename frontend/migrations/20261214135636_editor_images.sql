-- The editors' image library (crate::editor::images): pictures content
-- editors upload for their assistants to use on pages. Each is an untracked
-- upload, served at path, with what it is called and what it shows.

CREATE TABLE editor_images (
    image_id TEXT PRIMARY KEY NOT NULL,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    -- What the picture shows, for its alt text.
    alt TEXT NOT NULL,
    width INTEGER,
    height INTEGER,
    uploaded_by TEXT NOT NULL,
    uploaded TEXT NOT NULL,
    -- Taken out of the library. The file stays, for the pages that use it.
    retired INTEGER NOT NULL DEFAULT 0
) STRICT;
