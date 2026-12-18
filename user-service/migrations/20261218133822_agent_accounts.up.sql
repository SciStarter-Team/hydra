-- An agent account is one an AI assistant browses the site as, through a
-- session opened by the staff MCP tool `open_browser_session`. Orrery
-- creates the accounts and marks them (core_user.is_agent); the user sync
-- carries the mark here. Such an account is never signed in interactively,
-- its sessions are read-only, and it is left out of search, mailing, email
-- and statistics by explicit rule.
ALTER TABLE "users" ADD COLUMN "is_agent" INTEGER NOT NULL DEFAULT 0;
