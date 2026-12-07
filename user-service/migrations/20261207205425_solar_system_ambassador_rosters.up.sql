-- NASA's Solar System Ambassadors rosters. NASA sends its complete list from
-- time to time, and each is kept, dated by the day it describes, so that the
-- report can answer as of any day (`common::ssa_progress::report`).
--
-- Copied from orrery while orrery keeps the roster (`orrery_id`); a roster
-- loaded here has none, and names who loaded it. The rosters are read in the
-- order they were loaded: orrery's in orrery's order, then hydra's in
-- hydra's. Of two rosters dated the same day, the one loaded later is in
-- force.
--
-- They replace the single undated roster copied from orrery, which orrery
-- has filed as its first dated roster. The copy refills from orrery's feed.
DROP TABLE "solar_system_ambassadors";

CREATE TABLE "solar_system_ambassador_rosters" (
    "roster_id" INTEGER PRIMARY KEY,
    "orrery_id" INTEGER UNIQUE,
    -- YYYY-MM-DD.
    "as_of" TEXT NOT NULL,
    -- A timestamp, in UTC.
    "uploaded" TEXT NOT NULL,
    "uploaded_by" TEXT REFERENCES "users" ("user_id") ON DELETE SET NULL,
    -- The name of the file it was read from.
    "source" TEXT NOT NULL DEFAULT ''
) STRICT;

-- Each roster's addresses, trimmed and in lower case, the one form a match
-- looks for.
CREATE TABLE "solar_system_ambassador_roster_addresses" (
    "roster_id" INTEGER NOT NULL
        REFERENCES "solar_system_ambassador_rosters" ("roster_id") ON DELETE CASCADE,
    "email" TEXT NOT NULL,
    PRIMARY KEY ("roster_id", "email")
) STRICT, WITHOUT ROWID;

CREATE INDEX "solar_system_ambassador_roster_addresses_by_email"
    ON "solar_system_ambassador_roster_addresses" ("email");
