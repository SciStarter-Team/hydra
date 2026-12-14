-- Natural Earth's countries and states, and the states or countries each
-- event held in an area stands for: the address search engines ask of an
-- event with no one place, as orrery's core 0325 keeps them.
--
-- `admin_areas` is filled from `data/admin_areas.geojson.gz` (Natural
-- Earth 5.1.1, public domain, simplified to 0.01 degree), compiled into the
-- frontend, which loads it when what it holds differs (`crate::admin_area`).
-- The box of each shape is kept as plain numbers, so the few near an area
-- are found by comparing them, before any shape is measured.
create table admin_areas (
       "admin_area_id" integer primary key,
       "kind" text not null check ("kind" in ('country', 'state')),
       "name" text not null,

       -- The country it is or lies in, by name and by ISO 3166-1 alpha-2
       -- code; a few disputed or special areas have no code.
       "country" text not null,
       "country_code" text not null,

       -- Its area on the ground, which ranks areas by size: in degrees, a
       -- country far from the equator would look larger than it is.
       "square_km" real not null,

       "min_x" real not null,
       "min_y" real not null,
       "max_x" real not null,
       "max_y" real not null
);

select AddGeometryColumn('admin_areas', 'shape', 4326, 'MULTIPOLYGON', 'XY');

create index admin_areas_by_box on admin_areas("min_x", "max_x");

-- What each event held in an area stands for, with each one's share of
-- the area's land, which orders them. A cache of what the rule in
-- `crate::admin_area` says, rebuilt from geometry and never edited
-- directly, kept with the event's regions (`crate::region::refresh_event`).
create table event_admin_areas (
       "event_id" text not null,
       "admin_area_id" integer not null,
       "share" real not null,
       primary key ("event_id", "admin_area_id")
) strict;
