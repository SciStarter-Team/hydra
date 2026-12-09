-- An event is searched by more about who it's for (limited_to), and by the
-- names of its event types (formats, programs, venues) and its topics, as
-- well as what it was searched by before (orrery's push_event_phrase, from
-- Darlene's Event Finder simplification, Dec 2026). Both finders search
-- events through entities_fts, so both find them by these.
--
-- entities_fts_documents stays the one place that says what is indexed
-- (migration 20261029192813), so it is made again with the event's arm
-- reading the new columns; the project and page arms are as they were. An
-- event's picks and the names of what it picks live in choice_assignments
-- and choice_values, so the triggers below refresh an event's entry when
-- either changes, as the triggers of migration 20261110213547 do for
-- events_fts.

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
    (SELECT d.text FROM entities_fts_descriptions d
     WHERE d.entity_type = 'Project' AND d.target = p.project_id) || char(10) ||
    p.goal || char(10) ||
    p.task || char(10) ||
    p.search_terms || char(10) ||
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
    CASE WHEN ev.entirely_online THEN 'Online' ELSE ev.location_name END || char(10) ||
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

DELETE FROM entities_fts WHERE entity_type = 'Event';
INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
SELECT slug, entity_type, entity_id, title, summary
FROM entities_fts_documents WHERE entity_type = 'Event';

-- An event picking a value, or no longer picking it, changes what it's
-- indexed under. A pick may move between lists along with its value.

CREATE TRIGGER entities_fts_event_choice_assigned AFTER INSERT ON choice_assignments
WHEN (NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic')
 AND EXISTS (SELECT 1 FROM events WHERE event_id = NEW.target)
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = NEW.target;
END;

CREATE TRIGGER entities_fts_event_choice_moved AFTER UPDATE ON choice_assignments
WHEN (NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic'
      OR OLD.list IN (SELECT list FROM event_type_lists) OR OLD.list = 'Topic')
 AND EXISTS (SELECT 1 FROM events WHERE event_id = NEW.target)
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = NEW.target;
END;

CREATE TRIGGER entities_fts_event_choice_unassigned AFTER DELETE ON choice_assignments
WHEN (OLD.list IN (SELECT list FROM event_type_lists) OR OLD.list = 'Topic')
 AND EXISTS (SELECT 1 FROM events WHERE event_id = OLD.target)
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = OLD.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = OLD.target;
END;

-- A value arriving after the events that pick it, renamed, or removed,
-- changes what those events are indexed under.

CREATE TRIGGER entities_fts_event_choice_added AFTER INSERT ON choice_values
WHEN NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic'
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
END;

CREATE TRIGGER entities_fts_event_choice_renamed AFTER UPDATE OF "name" ON choice_values
WHEN NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic'
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
END;

CREATE TRIGGER entities_fts_event_choice_removed AFTER DELETE ON choice_values
WHEN OLD.list IN (SELECT list FROM event_type_lists) OR OLD.list = 'Topic'
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = OLD.list AND value = OLD.slug);
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = OLD.list AND value = OLD.slug);
END;
