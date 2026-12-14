-- orrery's events that a bridge here is matched against, rather than taken as
-- covering whole: those from before the bridge could be relied on to have
-- credited every contribution it covers (see `participation_matching`).
--
-- An event's group -- the account, project and origin of the bridge rows it
-- is matched with -- and its time and repetitions, which matching needs and
-- the ledger does not keep. The ledger keeps what the log holds for it, as
-- for every event.
CREATE TABLE participation_matched (
    source_id INTEGER PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    origin INTEGER NOT NULL,
    "when" TEXT NOT NULL,
    repetitions INTEGER NOT NULL
);

CREATE INDEX participation_matched_group ON participation_matched (user_id, entity_id, origin);
