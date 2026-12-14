-- Who may edit the site's pages through an AI assistant (the editor MCP),
-- and upload pictures for them. Granted by staff, one person at a time;
-- being staff does not by itself make someone an editor.
CREATE TABLE content_editors (
    user_id TEXT PRIMARY KEY,      -- ULID
    granted_by TEXT NOT NULL,      -- ULID of the staff member who granted it
    granted TEXT NOT NULL          -- TimeString
) STRICT;
