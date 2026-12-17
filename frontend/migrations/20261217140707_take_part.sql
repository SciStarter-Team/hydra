-- Where, when and how people take part in a project, as the project form
-- asks it (orrery's core 0329; `crate::project::where_and_how`):
--
-- - how people take part, any of: online, at home offline, outdoors on
--   their own, at a specific place or event;
-- - for a project done at home or at a place, whether people will be
--   outside: 'yes', 'some' (of the time) or 'no', '' when not asked;
-- - when people can take part: 'anytime', 'schedule', 'season' or
--   'nature', '' when not answered; and for one in season its months, 1 to
--   12, joined by commas ("4,5,6");
-- - for a project open in certain countries, their ISO 3166-1 alpha-2
--   codes, joined by commas in the order chosen ("CA,MX"); its `regions`
--   are their shapes.
alter table projects add column "take_part_online" boolean not null default false;
alter table projects add column "take_part_at_home" boolean not null default false;
alter table projects add column "take_part_outdoors" boolean not null default false;
alter table projects add column "take_part_at_a_place" boolean not null default false;
alter table projects add column "take_part_outside" text not null default '';
alter table projects add column "take_part_when" text not null default '';
alter table projects add column "take_part_months" text not null default '';
alter table projects add column "countries" text not null default '';

-- Every project answered from what its older fields say, as core 0329
-- answers orrery's (`where_and_how::inferred`, as it reads today): virtual
-- is online, the activity "At home" (orrery's 37) is at home, an address is
-- a place, outdoors anywhere else is outdoors on one's own, and whether
-- people at home or at a place are outside is read from indoors and
-- outdoors. On demand is anytime. A synced project is answered again by
-- orrery's feed, once orrery sends the answers.
update projects set
    "take_part_online" = "entirely_online",
    "take_part_at_home" = exists (
        select 1 from choice_assignments a
        join choice_values v on v."list" = a."list" and v."slug" = a."value"
        where a."target" = projects."project_id" and a."list" = 'Activity'
          and v."orrery_id" = 37
    ),
    "take_part_outdoors" = "outdoors" and "location_type" <> 'At a specific address',
    "take_part_at_a_place" = "location_type" = 'At a specific address',
    "take_part_when" = case when "on_demand" then 'anytime' else '' end;

update projects set "take_part_outside" = case
        when "indoors" and "outdoors" then 'some'
        when "outdoors" then 'yes'
        when "indoors" then 'no'
        else ''
    end
where "take_part_at_home" or "take_part_at_a_place";
