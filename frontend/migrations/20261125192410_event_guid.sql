-- The identifier a partner gave an event it added through the API
-- (`/api/event/add`), by which it updates it; blank for one that wasn't.
ALTER TABLE events ADD COLUMN guid TEXT NOT NULL DEFAULT '';
CREATE INDEX events_guid ON events (guid) WHERE guid != '';
