-- NASA's Solar System Ambassadors roster: the addresses NASA gave SciStarter,
-- each stored trimmed and in lower case, the one form a match looks for.
--
-- Copied from orrery while orrery keeps it (`orrery_id`); rows made here have
-- none. The roster may name an address twice, so addresses are not unique;
-- whoever counts the roster counts distinct addresses.
CREATE TABLE "solar_system_ambassadors" (
    "id" INTEGER PRIMARY KEY,
    "email" TEXT NOT NULL,
    "orrery_id" INTEGER UNIQUE
) STRICT;

CREATE INDEX "solar_system_ambassadors_by_email" ON "solar_system_ambassadors" ("email");
