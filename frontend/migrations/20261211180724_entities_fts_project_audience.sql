-- A project is searched by who it's for (limited_to) as well, as an event
-- already is and as orrery's project finder now searches (Daniel, Dec 11
-- 2026): by its name, tags, goal, task, description, search terms, origin,
-- presenter, who it's for and website's host.
--
-- entities_fts_documents stays the one place that says what is indexed
-- (migration 20261029192813), so it is made again as migration
-- 20261210152934 left it but for the project's limited_to; the triggers
-- that read it are unchanged, and already follow every change to a
-- project. Every project entry is then made again from it.

DROP VIEW entities_fts_documents;

-- Each arm repeats the condition of the partial index entities_by_target,
-- which SQLite does not infer from the kind test, so that the triggers'
-- lookups by project, event or page id use that index.
CREATE VIEW entities_fts_documents (slug, entity_type, entity_id, title, summary) AS
SELECT
    e.slug,
    'Project',
    p.project_id,
    p.name,
    p.presenter || char(10) ||
    p.limited_to || char(10) ||
    (SELECT d.text FROM entities_fts_descriptions d
     WHERE d.entity_type = 'Project' AND d.target = p.project_id) || char(10) ||
    p.goal || char(10) ||
    p.task || char(10) ||
    p.search_terms || char(10) ||
    p.origin || char(10) ||
    p.tags_text || char(10) ||
    (SELECT h.host FROM entities_fts_project_hosts h WHERE h.project_id = p.project_id)
FROM entities e
JOIN projects p ON p.project_id = e.target
WHERE e.kind = 'Project' AND e.publish = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder')

UNION ALL

SELECT
    e.slug,
    'Event',
    ev.event_id,
    ev.name,
    ev.presenter || char(10) ||
    (SELECT d.text FROM entities_fts_descriptions d
     WHERE d.entity_type = 'Event' AND d.target = ev.event_id) || char(10) ||
    ev.tags_text || char(10) ||
    ev.limited_to || char(10) ||
    COALESCE(
        (SELECT group_concat(n.name, ' ') FROM choice_names n
         WHERE n.target = ev.event_id
           AND (n.list IN (SELECT list FROM event_type_lists) OR n.list = 'Topic')),
        '')
FROM entities e
JOIN events ev ON ev.event_id = e.target
WHERE e.kind = 'Event' AND e.publish = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder')

UNION ALL

SELECT
    e.slug,
    pc.kind,
    pc.pagecontent_id,
    pc.name,
    pc.name || ': ' ||
    CASE
        WHEN LENGTH(pc.content) > 200 THEN SUBSTR(pc.content, 1, 197) || '...'
        ELSE pc.content
    END
FROM entities e
JOIN pagecontent pc ON pc.pagecontent_id = e.target AND pc.kind = e.kind
WHERE e.kind IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND e.publish = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder');

DELETE FROM entities_fts WHERE entity_type = 'Project';
INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
SELECT slug, entity_type, entity_id, title, summary
FROM entities_fts_documents WHERE entity_type = 'Project';
