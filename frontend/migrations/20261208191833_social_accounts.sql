-- An event's social media accounts, as a project's, which posts sharing it
-- mention: its Facebook, Instagram and LinkedIn pages and its name on X.
-- And a project's LinkedIn page, which it had in orrery but not here.
ALTER TABLE events ADD COLUMN twitter_name TEXT NOT NULL DEFAULT '';
ALTER TABLE events ADD COLUMN facebook_page TEXT NOT NULL DEFAULT '';
ALTER TABLE events ADD COLUMN instagram_page TEXT NOT NULL DEFAULT '';
ALTER TABLE events ADD COLUMN linkedin_page TEXT NOT NULL DEFAULT '';
ALTER TABLE projects ADD COLUMN linkedin_page TEXT NOT NULL DEFAULT '';
