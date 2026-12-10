-- Two projects that may be one project listed twice
-- (crate::project::possible_duplicate): `project_id`, found when it was
-- added, and `matches_id`, the earlier project it matches. Until staff
-- decide, an unpublished `project_id` is held back from its import batch
-- (crate::staff::import_review).
--
-- A pair is known by its two projects, which every frontend instance
-- agrees on, so the pair is the key. One copied from orrery also carries
-- orrery's id for it, which the sync's sweep matches against orrery's ids.
-- Neither project is a foreign key: the sync may copy a pair before the
-- project sync has copied one of its projects.
create table "possible_duplicates" (
       "project_id" text not null,
       "matches_id" text not null,
       "orrery_id" integer unique,
       "same_name" boolean not null,
       "same_website" boolean not null,
       "found" text not null,
       -- '' while undecided; 'distinct' (not duplicates), 'project' (the
       -- later is the duplicate) or 'matches' (the earlier is).
       "resolution" text not null default ''
                    check ("resolution" in ('', 'distinct', 'project', 'matches')),
       "resolved_at" text,
       "resolved_by" text,
       primary key ("project_id", "matches_id")
);

create index "possible_duplicates_by_matches_id" on "possible_duplicates" ("matches_id");

-- The pairs still to decide on: unresolved, and neither project marked a
-- duplicate (on its admin page, say), which settles the question. A pair
-- one of whose projects is gone is no question either; orrery deletes such
-- a pair with the project. The one statement of the rule, which the import
-- review's hold, its count and the duplicates page all read.
create view "undecided_possible_duplicates" as
select d.*
  from "possible_duplicates" d
  join "projects" p on p."project_id" = d."project_id"
  join "projects" m on m."project_id" = d."matches_id"
 where d."resolution" = ''
   and not p."duplicate"
   and not m."duplicate";
