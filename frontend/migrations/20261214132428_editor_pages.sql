-- Pages written by content editors' assistants (crate::editor::page).
--
-- A page is a row of editor_pages naming two of its revisions: the head,
-- the latest saved, and the live one, which visitors see while its entity is
-- published. Revisions are never changed or removed, so that any can be
-- restored. A peer is sent a page with both revisions it names
-- (EditorPage::store), and saves all three in one transaction, so a page
-- never names a revision its database lacks.

CREATE TABLE editor_page_revisions (
    revision_id TEXT PRIMARY KEY NOT NULL,
    page_id TEXT NOT NULL,
    title TEXT NOT NULL,
    description TEXT NOT NULL,
    -- The picture shown when the page is shared, and its description.
    image TEXT,
    image_alt TEXT,
    -- What kind of page it is to search engines (crate::editor::metadata).
    page_type TEXT NOT NULL,
    -- Whether search engines, and the site's own search, may list it.
    indexable INTEGER NOT NULL,
    -- Who wrote it, for an article.
    author TEXT,
    -- The page's body, as checked and cleaned when it was saved.
    html TEXT NOT NULL,
    -- Its plain text, for search.
    text TEXT NOT NULL,
    -- The Tailwind utilities it uses, built when it was saved.
    css TEXT NOT NULL,
    -- The condition classes it uses (crate::editor::condition), one to a line.
    conditions TEXT NOT NULL,
    -- Who saved it, or nothing when no one person did (a conversion made
    -- through the staff content MCP, whose tokens name no one).
    saved_by TEXT,
    -- The assistant that saved it, as named by its OAuth client.
    via TEXT NOT NULL,
    -- What the change was, in the words of whoever made it.
    note TEXT
) STRICT;

CREATE INDEX editor_page_revisions_by_page ON editor_page_revisions (page_id, revision_id);

CREATE TABLE editor_pages (
    page_id TEXT PRIMARY KEY NOT NULL,
    head TEXT NOT NULL REFERENCES editor_page_revisions (revision_id),
    live TEXT REFERENCES editor_page_revisions (revision_id),
    created TEXT NOT NULL,
    -- When it was first published, its datePublished.
    first_published TEXT
) STRICT;

-- A published page is searched by its live title, description and text,
-- unless that revision asks to be left out of search.
-- The view is made again as migration 20261211180724 left it, with the
-- arm for editor pages added.

DROP VIEW entities_fts_documents;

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

CREATE TRIGGER entities_fts_editor_page_insert AFTER INSERT ON editor_pages
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'EditorPage' AND entity_id = NEW.page_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents
    WHERE entity_type = 'EditorPage' AND entity_id = NEW.page_id;
END;

CREATE TRIGGER entities_fts_editor_page_update AFTER UPDATE ON editor_pages
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'EditorPage' AND entity_id = OLD.page_id;
    INSERT INTO entities_fts (slug, entity_type, entity_id, title, summary)
    SELECT slug, entity_type, entity_id, title, summary
    FROM entities_fts_documents
    WHERE entity_type = 'EditorPage' AND entity_id = NEW.page_id;
END;

CREATE TRIGGER entities_fts_editor_page_delete AFTER DELETE ON editor_pages
BEGIN
    DELETE FROM entities_fts WHERE entity_type = 'EditorPage' AND entity_id = OLD.page_id;
END;
