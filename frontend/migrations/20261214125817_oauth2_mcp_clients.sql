-- OAuth for MCP clients (AI assistants connecting on an editor's behalf).

-- How a client proves itself at the token endpoint: 'client_secret_post' or
-- 'client_secret_basic' for a confidential client, 'none' for a public one,
-- which proves itself with PKCE alone. Clients made in the admin are
-- confidential.
ALTER TABLE oauth2_clients
    ADD COLUMN token_endpoint_auth_method TEXT NOT NULL DEFAULT 'client_secret_post';

-- How the client came to be known: 'admin' (made by staff), 'registered'
-- (dynamic client registration, RFC 7591), or 'metadata_document' (its
-- client_id is the URL of a Client ID Metadata Document, fetched on use).
ALTER TABLE oauth2_clients
    ADD COLUMN registration TEXT NOT NULL DEFAULT 'admin';

-- The client's home page, as it described itself, shown on the consent page.
ALTER TABLE oauth2_clients ADD COLUMN client_uri TEXT;

-- When a metadata-document client's document was last fetched.
ALTER TABLE oauth2_clients ADD COLUMN fetched TEXT;

-- The resource (RFC 8707) a grant is for: the URL of the MCP endpoint it may
-- be used at. NULL for a grant made without one, which is good only at the
-- provider's own endpoints (userinfo).
ALTER TABLE oauth2_authorization_codes ADD COLUMN resource TEXT;
ALTER TABLE oauth2_access_tokens ADD COLUMN resource TEXT;
ALTER TABLE oauth2_refresh_tokens ADD COLUMN resource TEXT;
