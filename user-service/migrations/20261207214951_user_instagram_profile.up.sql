-- A user's Instagram account, as "@name" (orrery's User.instagram_profile,
-- core migration 0315). Kept like twitter_profile: absent until given.
ALTER TABLE "users" ADD COLUMN "instagram_profile" TEXT;
