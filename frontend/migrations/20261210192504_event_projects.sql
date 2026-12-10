-- The projects people take part in an event through (orrery's event
-- attribute `projects`), in the order they were picked: `position` counts
-- from 0. An event names a project at most once.
CREATE TABLE "event_projects" (
       "event_id" text not null,
       "project_id" text not null,
       "position" integer not null,
       primary key ("event_id", "project_id")
);

CREATE INDEX "event_projects_by_project_id" ON "event_projects" ("project_id");

-- The events part of a larger one, which its page lists, and which the
-- check that an event isn't part of one under it walks down.
CREATE INDEX "events_by_part_of" ON "events" ("part_of") WHERE "part_of" IS NOT NULL;

-- Orrery's id for an event, by which /api/event/add names a larger event
-- (`part_of`), as orrery's API does; none for one made in hydra.
ALTER TABLE events ADD COLUMN legacy_id INTEGER;
CREATE INDEX "events_by_legacy_id" ON "events" ("legacy_id") WHERE "legacy_id" IS NOT NULL;

-- Rewind the event sync so orrery is asked for every event again: the
-- events copied so far came without their orrery ids, and, from an orrery
-- with core 0324, an event's projects come with the rest of it. Deleting
-- the rows rather than assigning them restores the defaults the sync itself
-- falls back to. The misc table is created by common::shared::init, which
-- runs before migrations.
DELETE FROM misc WHERE key IN (
    'event-sync-bookmark-update',
    'event-sync-bookmark-id'
);
