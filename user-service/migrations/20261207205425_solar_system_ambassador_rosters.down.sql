-- Back to the single undated roster, empty: the old sync refills it from
-- orrery's current roster within the hour.
DROP TABLE "solar_system_ambassador_roster_addresses";
DROP TABLE "solar_system_ambassador_rosters";

CREATE TABLE "solar_system_ambassadors" (
    "id" INTEGER PRIMARY KEY,
    "email" TEXT NOT NULL,
    "orrery_id" INTEGER UNIQUE
) STRICT;

CREATE INDEX "solar_system_ambassadors_by_email" ON "solar_system_ambassadors" ("email");
