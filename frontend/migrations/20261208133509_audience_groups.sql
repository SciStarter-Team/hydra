-- Who a project or an event is for, the same for both (orrery core 0316 and
-- 0317, Darlene's audience redesign): open to everyone or for specific
-- audiences; which audiences, from a list of its own; the ages it suits, as
-- age bands of the Audience list; and more about who it's for, in the
-- organizer's words (`limited_to`). See frontend/src/audience.rs.

-- The age an Audience value's band starts at; the bands don't overlap, each
-- running to the next one's start, the oldest without end. Empty for a
-- value that isn't a band, such as the retired "Adults" and "Families".
ALTER TABLE choice_values ADD COLUMN age_from INTEGER;

-- The kind of audience an AudienceGroup value is, which the forms ask it
-- under: 'Professional', 'SciStarter' or 'Partner'.
ALTER TABLE choice_values ADD COLUMN audience_kind TEXT;

-- Whether an AudienceGroup value stands for an audience the list lacks
-- ("Other"), which `limited_to` then names.
ALTER TABLE choice_values ADD COLUMN other INTEGER NOT NULL DEFAULT 0;

-- Whether it's for specific audiences, rather than open to everyone. It
-- used to be said by `limited_to` having anything in it, which an event
-- saved before still does; `limited_to` now says more about who it's for,
-- which one open to everyone may have too ("Children must come with an
-- adult").
ALTER TABLE events ADD COLUMN specific_audience INTEGER NOT NULL DEFAULT 0;
UPDATE events SET specific_audience = 1
 WHERE TRIM(limited_to, char(32, 9, 10, 11, 12, 13, 160)) <> '';

ALTER TABLE projects ADD COLUMN specific_audience INTEGER NOT NULL DEFAULT 0;

-- More about who the project is for, as the event's.
ALTER TABLE projects ADD COLUMN limited_to TEXT NOT NULL DEFAULT '';
