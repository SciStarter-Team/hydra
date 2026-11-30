-- A project's references and investigators, keyed by orrery's id for each,
-- which the sync upserts on. orrery resends all of a project's rows whenever
-- the project changes, and the sync used to give each a new id, so a
-- project changed n times holds n copies of each. Of each group of
-- identical rows the one with the lowest id is kept, which every instance
-- holds under the same id.

ALTER TABLE project_references ADD COLUMN orrery_id INTEGER;
CREATE UNIQUE INDEX project_references_orrery_id
    ON project_references (orrery_id) WHERE orrery_id IS NOT NULL;

DELETE FROM project_references
WHERE reference_id NOT IN (
    SELECT min(reference_id) FROM project_references
    GROUP BY entity_id, label, reference_type, url, citation, detailed_citation
);

ALTER TABLE project_investigators ADD COLUMN orrery_id INTEGER;
CREATE UNIQUE INDEX project_investigators_orrery_id
    ON project_investigators (orrery_id) WHERE orrery_id IS NOT NULL;

DELETE FROM project_investigators
WHERE investigator_id NOT IN (
    SELECT min(investigator_id) FROM project_investigators
    GROUP BY entity_id, name, affiliation
);
