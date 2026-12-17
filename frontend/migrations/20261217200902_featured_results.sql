-- Staff-picked pages the header search lists first, marked Featured, for
-- the words people type that the pages' names don't use
-- (crate::search::featured). A page is listed once, however its address is
-- capitalized. `terms` is a JSON array of strings.
CREATE TABLE featured_results (
    link TEXT NOT NULL PRIMARY KEY COLLATE NOCASE,
    label TEXT NOT NULL,
    terms TEXT NOT NULL DEFAULT '[]',
    position INTEGER NOT NULL DEFAULT 0
);
