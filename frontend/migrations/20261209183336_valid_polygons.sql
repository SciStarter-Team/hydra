-- Every polygon is stored valid, so that nothing which reads one has to
-- repair it first (orrery core 0321 does the same, Dec 2026). Repairing at
-- query time, as the finders did, cost the bulk of a search near a place.
--
-- The triggers are the one place the repair is said, whoever writes the
-- shape: an edit, the API, the sync from orrery, a peer. The repair is
-- orrery's, ST_Multi(ST_CollectionExtract(ST_MakeValid(x), 3)): the polygonal
-- part of the valid shape, as a MultiPolygon, which leaves NULL when nothing
-- with an area is left. It is applied only when the shape isn't valid
-- already, so a valid shape is stored exactly as written, and the repair's
-- own update, being valid, doesn't trigger it again.

CREATE TRIGGER projects_regions_valid_on_insert AFTER INSERT ON projects
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS NOT 1
BEGIN
    UPDATE projects SET regions = ST_Multi(ST_CollectionExtract(ST_MakeValid(new.regions), 3))
    WHERE rowid = new.rowid;
END;

CREATE TRIGGER projects_regions_valid_on_update AFTER UPDATE OF regions ON projects
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS NOT 1
BEGIN
    UPDATE projects SET regions = ST_Multi(ST_CollectionExtract(ST_MakeValid(new.regions), 3))
    WHERE rowid = new.rowid;
END;

CREATE TRIGGER events_regions_valid_on_insert AFTER INSERT ON events
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS NOT 1
BEGIN
    UPDATE events SET regions = ST_Multi(ST_CollectionExtract(ST_MakeValid(new.regions), 3))
    WHERE rowid = new.rowid;
END;

CREATE TRIGGER events_regions_valid_on_update AFTER UPDATE OF regions ON events
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS NOT 1
BEGIN
    UPDATE events SET regions = ST_Multi(ST_CollectionExtract(ST_MakeValid(new.regions), 3))
    WHERE rowid = new.rowid;
END;

CREATE TRIGGER regions_value_valid_on_insert AFTER INSERT ON regions
WHEN new.value IS NOT NULL AND ST_IsValid(new.value) IS NOT 1
BEGIN
    UPDATE regions SET value = ST_Multi(ST_CollectionExtract(ST_MakeValid(new.value), 3))
    WHERE rowid = new.rowid;
END;

CREATE TRIGGER regions_value_valid_on_update AFTER UPDATE OF value ON regions
WHEN new.value IS NOT NULL AND ST_IsValid(new.value) IS NOT 1
BEGIN
    UPDATE regions SET value = ST_Multi(ST_CollectionExtract(ST_MakeValid(new.value), 3))
    WHERE rowid = new.rowid;
END;

-- The shapes already stored, repaired by the triggers above. The region
-- sync rebuilds which regions each project and event falls in, because the
-- matching rule it records (crate::region::rule) now names stored-valid
-- shapes.
UPDATE projects SET regions = regions
WHERE regions IS NOT NULL AND ST_IsValid(regions) IS NOT 1;

UPDATE events SET regions = regions
WHERE regions IS NOT NULL AND ST_IsValid(regions) IS NOT 1;

UPDATE regions SET value = value
WHERE value IS NOT NULL AND ST_IsValid(value) IS NOT 1;
