-- Two of orrery's entity options (`core_entity.options`) a project page
-- reads: whether saying you took part records a contribution rather than
-- a join (`click_is_participation`), and the picture the page is shared
-- with in place of its own (`opengraph_image`, a media path or address;
-- empty for none).
ALTER TABLE "projects" ADD COLUMN "click_is_participation" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE "projects" ADD COLUMN "opengraph_image" TEXT NOT NULL DEFAULT '';
