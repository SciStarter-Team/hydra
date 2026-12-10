-- Every project's and event's area as a map draws it, as GeoJSON: its
-- `regions` simplified in proportion to its own extent, so that a
-- continent-sized area sheds the vertices it couldn't show at display scale
-- while a single valley keeps its shape, and written to six decimal places
-- (about 10 cm). The one place this is said for every page and card that
-- shows an area on a map; orrery's is its `coverage_display_geojson` (core
-- migration 0283), whose tolerance and precision these are.
--
-- Read it by `target`, a project's or an event's id, which every arm of the
-- view finds by its index.

CREATE VIEW coverage_display (target, geojson) AS
SELECT
    target,
    AsGeoJSON(
        SimplifyPreserveTopology(
            regions,
            max(
                max(MbrMaxX(regions) - MbrMinX(regions), MbrMaxY(regions) - MbrMinY(regions)) / 500.0,
                0.000001
            )
        ),
        6
    )
FROM (
    SELECT project_id AS target, regions FROM projects WHERE regions IS NOT NULL
    UNION ALL
    SELECT event_id, regions FROM events WHERE regions IS NOT NULL
);
