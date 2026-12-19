-- What's searched reads as a visitor reads it, as orrery's finder reads it
-- (shared/search-words.json there, frontend/search-words.json here):
--
-- A description is its visible text: HTML tags and their attributes
-- dropped, entities decoded, script and style left out, inline elements
-- running on into the words around them and every other element breaking
-- words. SQL can't read HTML, so the text is read in Rust
-- (crate::search::document) and kept in description_texts with the
-- description it was read from. A description is searched by that text
-- while it's still the description stored, and as stored until then: every
-- save of a description stores its text, and the frontend fills in any
-- that's missing or stale as it starts.
--
-- Apostrophes are deleted from everything searched, as a search deletes
-- them from what's typed: "children's" is the word "childrens", and
-- "O'Brien" is "obrien", however either is written.

CREATE TABLE description_texts (
    -- 'Project' or 'Event'.
    entity_type TEXT NOT NULL,

    -- The project's or event's id.
    target TEXT NOT NULL,

    -- The description the text was read from.
    source TEXT NOT NULL,

    text TEXT NOT NULL,
    PRIMARY KEY (entity_type, target)
) STRICT;

DROP VIEW entities_fts_descriptions;

-- Quill Delta JSON, whose text is the "insert" strings of its ops, read so
-- here until its text is stored, as any other description is read as
-- stored. The CASE tests validity first because the JSON functions raise
-- errors on malformed JSON.
CREATE VIEW entities_fts_descriptions (entity_type, target, text) AS
SELECT
    c.entity_type,
    c.target,
    COALESCE(
        (SELECT t.text FROM description_texts t
         WHERE t.entity_type = c.entity_type AND t.target = c.target AND t.source = c.content),
        CASE
            WHEN NOT json_valid(c.content) THEN c.content
            WHEN json_type(c.content, '$.ops') = 'array' THEN COALESCE(
                (SELECT group_concat(json_extract(op.value, '$.insert'), '')
                 FROM json_each(c.content, '$.ops') AS op
                 WHERE json_type(op.value, '$.insert') = 'text'),
                '')
            ELSE c.content
        END)
FROM (
    SELECT 'Project' AS entity_type, project_id AS target, description AS content FROM projects
    UNION ALL
    SELECT 'Event', event_id, description FROM events
) c;

-- What each published thing is searched by, as written: the view
-- migration 20261214132428 made, renamed, unchanged. entities_fts_documents
-- reads it with its apostrophes deleted.
DROP VIEW entities_fts_documents;

CREATE VIEW entities_fts_written (slug, entity_type, entity_id, title, summary) AS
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
WHERE e.kind IN ('Wysiwyg', 'DressedHtml', 'RawHtml') AND e.publish = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder')

UNION ALL

SELECT
    e.slug,
    'EditorPage',
    p.page_id,
    r.title,
    r.description || char(10) || r.text
FROM entities e
JOIN editor_pages p ON p.page_id = e.target
JOIN editor_page_revisions r ON r.revision_id = p.live
WHERE e.kind = 'EditorPage' AND e.publish = 1 AND r.indexable = 1 AND e.kind NOT IN ('Redirect', 'WordPress', 'Placeholder');

CREATE VIEW entities_fts_documents (slug, entity_type, entity_id, title, summary) AS
SELECT
    slug,
    entity_type,
    entity_id,
    replace(replace(title, '''', ''), '’', ''),
    replace(replace(summary, '''', ''), '’', '')
FROM entities_fts_written;

-- A description's text, stored or changed, changes what its project or
-- event is searched by.
CREATE TRIGGER entities_fts_description_text_insert AFTER INSERT ON description_texts
BEGIN
    DELETE FROM entities_fts WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
END;

CREATE TRIGGER entities_fts_description_text_update AFTER UPDATE ON description_texts
BEGIN
    DELETE FROM entities_fts WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents WHERE entity_type = NEW.entity_type AND entity_id = NEW.target;
END;

-- Every entry made again, its apostrophes deleted.
DELETE FROM entities_fts;
INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
SELECT slug, entity_type, entity_id, title, summary
FROM entities_fts_documents;
