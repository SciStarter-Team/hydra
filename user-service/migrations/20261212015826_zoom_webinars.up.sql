-- The webinars on SciStarter's Zoom account, for the Do NASA Science LIVE
-- figures of the Solar System Ambassadors report
-- (`common::ssa_progress::dnsl`). The same tables as orrery's
-- `frontend_zoom*`, which staff fill by importing from Zoom on orrery's
-- `/ssa-progress`; until hydra imports from Zoom itself these are copied
-- from orrery's `/staff/sync/zoom_webinars`, each webinar whole
-- (`zoom_webinars.rs`).
--
-- A webinar is known by Zoom's id for it, the same on both sites. Times are
-- RFC 3339 timestamps in UTC; days are `YYYY-MM-DD`, in the webinar's own
-- time zone.
CREATE TABLE "zoom_webinars" (
    "zoom_id" INTEGER PRIMARY KEY,
    "topic" TEXT NOT NULL,
    -- IANA; its occurrences' and sessions' days are in it.
    "timezone" TEXT NOT NULL DEFAULT '',
    -- When an import last found it in Zoom.
    "imported" TEXT NOT NULL,
    -- When its occurrences and registrants were last read.
    "registrants_read" TEXT
) STRICT;

-- One scheduled time of a webinar. A webinar that happens once has one,
-- whose `occurrence_id` is blank.
CREATE TABLE "zoom_webinar_occurrences" (
    "occurrence_key" INTEGER PRIMARY KEY,
    "zoom_id" INTEGER NOT NULL REFERENCES "zoom_webinars" ("zoom_id") ON DELETE CASCADE,
    "occurrence_id" TEXT NOT NULL,
    "start" TEXT NOT NULL,
    "day" TEXT NOT NULL,
    UNIQUE ("zoom_id", "occurrence_id")
) STRICT;

-- Someone registered for a webinar, as Zoom approved them.
CREATE TABLE "zoom_registrants" (
    "registrant_key" INTEGER PRIMARY KEY,
    "zoom_id" INTEGER NOT NULL REFERENCES "zoom_webinars" ("zoom_id") ON DELETE CASCADE,
    "registrant_id" TEXT NOT NULL,
    "email" TEXT NOT NULL,
    "name" TEXT NOT NULL DEFAULT '',
    "registered" TEXT NOT NULL,
    UNIQUE ("zoom_id", "registrant_id")
) STRICT;

-- The occurrences each registrant registered for; none means all of them.
CREATE TABLE "zoom_registrant_occurrences" (
    "registrant_key" INTEGER NOT NULL REFERENCES "zoom_registrants" ("registrant_key") ON DELETE CASCADE,
    "occurrence_key" INTEGER NOT NULL REFERENCES "zoom_webinar_occurrences" ("occurrence_key") ON DELETE CASCADE,
    PRIMARY KEY ("registrant_key", "occurrence_key")
) STRICT;

-- A time a webinar was held, practice sessions among them.
CREATE TABLE "zoom_webinar_sessions" (
    "session_key" INTEGER PRIMARY KEY,
    "zoom_id" INTEGER NOT NULL REFERENCES "zoom_webinars" ("zoom_id") ON DELETE CASCADE,
    "uuid" TEXT NOT NULL UNIQUE,
    "start" TEXT NOT NULL,
    "day" TEXT NOT NULL,
    -- When its participant report was last read.
    "report_read" TEXT NOT NULL
) STRICT;

-- One join of a session; someone who left and came back has one for each
-- time.
CREATE TABLE "zoom_attendance" (
    "attendance_key" INTEGER PRIMARY KEY,
    "session_key" INTEGER NOT NULL REFERENCES "zoom_webinar_sessions" ("session_key") ON DELETE CASCADE,
    -- Blank for someone who joined without registering.
    "registrant_id" TEXT NOT NULL DEFAULT '',
    "email" TEXT NOT NULL DEFAULT '',
    "name" TEXT NOT NULL DEFAULT '',
    "joined" TEXT NOT NULL,
    "left" TEXT,
    "seconds" INTEGER NOT NULL DEFAULT 0
) STRICT;

CREATE INDEX "zoom_webinar_occurrences_by_webinar" ON "zoom_webinar_occurrences" ("zoom_id");
CREATE INDEX "zoom_registrants_by_webinar" ON "zoom_registrants" ("zoom_id");
CREATE INDEX "zoom_registrant_occurrences_by_occurrence" ON "zoom_registrant_occurrences" ("occurrence_key");
CREATE INDEX "zoom_webinar_sessions_by_webinar" ON "zoom_webinar_sessions" ("zoom_id");
CREATE INDEX "zoom_attendance_by_session" ON "zoom_attendance" ("session_key");
