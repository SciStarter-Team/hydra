-- Every project's and event's area is stored lightened: simplified to as few
-- points as keep its shape, by orrery's rule (`lightened` in
-- orrery/core/geography.py, core 0332, Dec 2026). An outline drawn from a
-- place search can run to tens of thousands of points, and every save that
-- moves an area intersects it with every region and every state and country,
-- so one such outline made each save of its page take most of a minute.
--
-- The rule:
--
-- - Each polygon is simplified on its own, keeping its topology, by at most
--   0.05 degrees (about 5.5 km, orrery's LIGHTENING_TOLERANCE), or by 1% of
--   the polygon's narrower side if that is less (LIGHTENING_SHARE). So a
--   small area, a neighbourhood say, keeps the shape it was drawn with and
--   never vanishes.
-- - The parts are united again, and kept valid, as a MultiPolygon. Simplified
--   apart, two polygons that nearly touch may come to overlap, which the
--   union makes whole.
-- - The whole is done again until a pass takes no point away: one pass can
--   leave a point the next would take, as where the union joins two parts
--   into one outline. A pass counts only if it leaves fewer points, since a
--   union adds points where parts cross. A shape the first pass makes no
--   lighter is kept exactly as written.
--
-- So lightening is idempotent: what's lightened has no point to spare, a
-- later save of it changes nothing, and a shape orrery has already
-- lightened arrives here unchanged.
--
-- The rule is said once, in the view `area_lightened`. SQLite allows no WITH
-- clause in a trigger, and the repetition needs one, so a trigger puts the
-- shape in `area_lightening`, reads the view, and empties the table again,
-- all inside the write that fired it.

CREATE TABLE area_lightening (shape BLOB NOT NULL);

CREATE VIEW area_lightened AS
WITH RECURSIVE passes(pass, shape, before) AS (
    SELECT 0, shape, NULL FROM area_lightening
    UNION ALL
    SELECT pass + 1,
        (
            WITH RECURSIVE parts(n, part) AS (
                SELECT 1, GeometryN(shape, 1)
                UNION ALL
                SELECT n + 1, GeometryN(shape, n + 1) FROM parts WHERE n < NumGeometries(shape)
            )
            SELECT ST_Multi(ST_CollectionExtract(ST_MakeValid(GUnion(
                SimplifyPreserveTopology(part, min(
                    0.05,
                    0.01 * min(MbrMaxX(part) - MbrMinX(part), MbrMaxY(part) - MbrMinY(part))
                ))
            )), 3))
            FROM parts
        ),
        ST_NPoints(shape)
    FROM passes
    -- Go on from a pass only if it was lighter than the one before.
    WHERE before IS NULL OR ST_NPoints(shape) < before
)
-- The last pass that was lighter than the one before; the shape as written
-- (pass 0) if none was.
SELECT shape, pass FROM passes
WHERE before IS NULL OR ST_NPoints(shape) < before
ORDER BY pass DESC
LIMIT 1;

-- These run on valid shapes only. An invalid one is first repaired by the
-- triggers of migration 20261209183336, whose own update then fires the
-- lightening one here; the lightening's update, being valid, leaves the
-- repair alone. SQLite keeps either from firing itself again.

CREATE TRIGGER projects_regions_light_on_insert AFTER INSERT ON projects
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS 1
BEGIN
    INSERT INTO area_lightening (shape) VALUES (new.regions);
    UPDATE projects SET regions = (SELECT shape FROM area_lightened)
    WHERE rowid = new.rowid AND (SELECT pass FROM area_lightened) > 0;
    DELETE FROM area_lightening;
END;

CREATE TRIGGER projects_regions_light_on_update AFTER UPDATE OF regions ON projects
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS 1
BEGIN
    INSERT INTO area_lightening (shape) VALUES (new.regions);
    UPDATE projects SET regions = (SELECT shape FROM area_lightened)
    WHERE rowid = new.rowid AND (SELECT pass FROM area_lightened) > 0;
    DELETE FROM area_lightening;
END;

CREATE TRIGGER events_regions_light_on_insert AFTER INSERT ON events
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS 1
BEGIN
    INSERT INTO area_lightening (shape) VALUES (new.regions);
    UPDATE events SET regions = (SELECT shape FROM area_lightened)
    WHERE rowid = new.rowid AND (SELECT pass FROM area_lightened) > 0;
    DELETE FROM area_lightening;
END;

CREATE TRIGGER events_regions_light_on_update AFTER UPDATE OF regions ON events
WHEN new.regions IS NOT NULL AND ST_IsValid(new.regions) IS 1
BEGIN
    INSERT INTO area_lightening (shape) VALUES (new.regions);
    UPDATE events SET regions = (SELECT shape FROM area_lightened)
    WHERE rowid = new.rowid AND (SELECT pass FROM area_lightened) > 0;
    DELETE FROM area_lightening;
END;

-- The areas already stored, lightened by the triggers above. The region sync
-- rebuilds which regions each project and event falls in, because the
-- matching rule it records (crate::region::rule) now names lightened shapes.
UPDATE projects SET regions = regions
WHERE regions IS NOT NULL AND ST_IsValid(regions) IS 1;

UPDATE events SET regions = regions
WHERE regions IS NOT NULL AND ST_IsValid(regions) IS 1;
