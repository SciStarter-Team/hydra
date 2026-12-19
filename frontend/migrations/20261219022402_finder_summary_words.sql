-- What a search finds of a project or event only in its description is a
-- weak match, which may be a word in passing: "turn over a few rocks" in a
-- project about water insects. The finders ask a language model about
-- those (crate::search::relevance), as orrery's do, so the index knows a
-- description's words apart from the rest:
--
-- * text: everything searched but the name, as the summary column held it
--   until now. What's found, and how rare a word is, are read from it
--   (with the name), so they're as they were.
-- * summary: the same without the description: what it says of itself
--   besides. A term in the name or the summary makes a strong match.
--
-- A page has no description apart from its text, so its summary is all
-- of it.
--
-- The header search's bm25 weights count the summary for nothing
-- (crate::search::FTS_RELEVANCE), so its ranking is as it was.

DROP VIEW entities_fts_documents;
DROP VIEW entities_fts_written;

-- The names of an event's types and topics, which are its words.
CREATE VIEW event_searched_choices (event_id, names) AS
SELECT n.target, group_concat(n.name, ' ')
FROM choice_names n
WHERE n.list IN (SELECT list FROM event_type_lists) OR n.list = 'Topic'
GROUP BY n.target;

-- What each published thing is searched by, as written: what comes before
-- its description, the description, and what comes after it, in the order
-- the index has always joined them. A page has only what comes before.
CREATE VIEW entities_fts_written (slug, entity_type, entity_id, title, before, description, after) AS
SELECT
    e.slug,
    'Project',
    p.project_id,
    p.name,
    p.presenter || char(10) ||
    p.limited_to,
    (SELECT d.text FROM entities_fts_descriptions d
     WHERE d.entity_type = 'Project' AND d.target = p.project_id),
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
    ev.presenter,
    (SELECT d.text FROM entities_fts_descriptions d
     WHERE d.entity_type = 'Event' AND d.target = ev.event_id),
    ev.tags_text || char(10) ||
    ev.limited_to || char(10) ||
    COALESCE((SELECT c.names FROM event_searched_choices c WHERE c.event_id = ev.event_id), '')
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
    END,
    NULL,
    NULL
FROM entities e
JOIN pagecontent pc ON pc.pagecontent_id = e.target AND pc.kind = e.kind
WHERE e.kind IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND e.publish = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder')

UNION ALL

SELECT
    e.slug,
    'EditorPage',
    p.page_id,
    r.title,
    r.description || char(10) || r.text,
    NULL,
    NULL
FROM entities e
JOIN editor_pages p ON p.page_id = e.target
JOIN editor_page_revisions r ON r.revision_id = p.live
WHERE e.kind = 'EditorPage' AND e.publish = 1 AND r.indexable = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder');

-- Each thing's entry, its apostrophes deleted.
CREATE VIEW entities_fts_documents (slug, entity_type, entity_id, title, text, summary) AS
SELECT
    slug,
    entity_type,
    entity_id,
    replace(replace(title, '''', ''), '’', ''),
    replace(replace(
        before || COALESCE(char(10) || description, '') || COALESCE(char(10) || after, ''),
        '''', ''), '’', ''),
    replace(replace(before || COALESCE(char(10) || after, ''), '''', ''), '’', '')
FROM entities_fts_written;

DROP TABLE entities_fts;

CREATE VIRTUAL TABLE entities_fts USING fts5(
    slug UNINDEXED,
    entity_type UNINDEXED,
    entity_id UNINDEXED,
    title,
    text,
    summary
);

-- Every trigger that writes an entry, writing the summary too.

DROP TRIGGER entities_fts_description_text_insert;
CREATE TRIGGER entities_fts_description_text_insert AFTER INSERT ON description_texts
BEGIN
    DELETE FROM entities_fts WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
END;

DROP TRIGGER entities_fts_description_text_update;
CREATE TRIGGER entities_fts_description_text_update AFTER UPDATE ON description_texts
BEGIN
    DELETE FROM entities_fts WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
END;

DROP TRIGGER entities_fts_editor_page_insert;
CREATE TRIGGER entities_fts_editor_page_insert AFTER INSERT ON editor_pages
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'EditorPage' AND entity_id = NEW.page_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents
    WHERE entity_type = 'EditorPage' AND entity_id = NEW.page_id;
END;

DROP TRIGGER entities_fts_editor_page_update;
CREATE TRIGGER entities_fts_editor_page_update AFTER UPDATE ON editor_pages
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'EditorPage' AND entity_id = OLD.page_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents
    WHERE entity_type = 'EditorPage' AND entity_id = NEW.page_id;
END;

DROP TRIGGER entities_fts_entity_insert;
CREATE TRIGGER entities_fts_entity_insert AFTER INSERT ON entities
BEGIN
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE slug = NEW.slug;
END;

DROP TRIGGER entities_fts_entity_update;
CREATE TRIGGER entities_fts_entity_update AFTER UPDATE ON entities
BEGIN
    DELETE FROM entities_fts WHERE slug = OLD.slug;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE slug = NEW.slug;
END;

DROP TRIGGER entities_fts_event_choice_added;
CREATE TRIGGER entities_fts_event_choice_added AFTER INSERT ON choice_values
WHEN NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic'
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
END;

DROP TRIGGER entities_fts_event_choice_assigned;
CREATE TRIGGER entities_fts_event_choice_assigned AFTER INSERT ON choice_assignments
WHEN (NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic')
 AND EXISTS (SELECT 1 FROM events WHERE event_id = NEW.target)
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = NEW.target;
END;

DROP TRIGGER entities_fts_event_choice_moved;
CREATE TRIGGER entities_fts_event_choice_moved AFTER UPDATE ON choice_assignments
WHEN (NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic'
      OR OLD.list IN (SELECT list FROM event_type_lists) OR OLD.list = 'Topic')
 AND EXISTS (SELECT 1 FROM events WHERE event_id = NEW.target)
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = NEW.target;
END;

DROP TRIGGER entities_fts_event_choice_removed;
CREATE TRIGGER entities_fts_event_choice_removed AFTER DELETE ON choice_values
WHEN OLD.list IN (SELECT list FROM event_type_lists) OR OLD.list = 'Topic'
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = OLD.list AND value = OLD.slug);
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = OLD.list AND value = OLD.slug);
END;

DROP TRIGGER entities_fts_event_choice_renamed;
CREATE TRIGGER entities_fts_event_choice_renamed AFTER UPDATE OF "name" ON choice_values
WHEN NEW.list IN (SELECT list FROM event_type_lists) OR NEW.list = 'Topic'
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id IN
        (SELECT target FROM choice_assignments WHERE list = NEW.list AND value = NEW.slug);
END;

DROP TRIGGER entities_fts_event_choice_unassigned;
CREATE TRIGGER entities_fts_event_choice_unassigned AFTER DELETE ON choice_assignments
WHEN (OLD.list IN (SELECT list FROM event_type_lists) OR OLD.list = 'Topic')
 AND EXISTS (SELECT 1 FROM events WHERE event_id = OLD.target)
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = OLD.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = OLD.target;
END;

DROP TRIGGER entities_fts_event_insert;
CREATE TRIGGER entities_fts_event_insert AFTER INSERT ON events
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = NEW.event_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = NEW.event_id;
END;

DROP TRIGGER entities_fts_event_update;
CREATE TRIGGER entities_fts_event_update AFTER UPDATE ON events
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Event' AND entity_id = OLD.event_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Event' AND entity_id = NEW.event_id;
END;

DROP TRIGGER entities_fts_pagecontent_insert;
CREATE TRIGGER entities_fts_pagecontent_insert AFTER INSERT ON pagecontent
BEGIN
    DELETE FROM entities_fts
    WHERE entity_type IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND entity_id = NEW.pagecontent_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents
    WHERE entity_type IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND entity_id = NEW.pagecontent_id;
END;

DROP TRIGGER entities_fts_pagecontent_update;
CREATE TRIGGER entities_fts_pagecontent_update AFTER UPDATE ON pagecontent
BEGIN
    DELETE FROM entities_fts
    WHERE entity_type IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND entity_id = OLD.pagecontent_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents
    WHERE entity_type IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND entity_id = NEW.pagecontent_id;
END;

DROP TRIGGER entities_fts_project_insert;
CREATE TRIGGER entities_fts_project_insert AFTER INSERT ON projects
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Project' AND entity_id = NEW.project_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Project' AND entity_id = NEW.project_id;
END;

DROP TRIGGER entities_fts_project_update;
CREATE TRIGGER entities_fts_project_update AFTER UPDATE ON projects
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'Project' AND entity_id = OLD.project_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
    SELECT slug, entity_type, entity_id, title, text, summary
    FROM entities_fts_documents WHERE entity_type = 'Project' AND entity_id = NEW.project_id;
END;

-- Every entry made again.
INSERT INTO entities_fts (slug, entity_type, entity_id, title, text, summary)
SELECT slug, entity_type, entity_id, title, text, summary
FROM entities_fts_documents;
