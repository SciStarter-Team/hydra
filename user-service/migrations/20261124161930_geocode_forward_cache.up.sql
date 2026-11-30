-- What OpenCage found first for a forward geocode, by the query and the
-- country it was searched in ('' for anywhere), with the state code of where
-- it found it, so a lookup that must be within a state can be answered from
-- here whether or not the place found is in it.
CREATE TABLE geocode_forward_cache (
    query TEXT NOT NULL,
    country TEXT NOT NULL,
    formatted TEXT NOT NULL,
    latitude REAL NOT NULL,
    longitude REAL NOT NULL,
    state_code TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (query, country)
);
