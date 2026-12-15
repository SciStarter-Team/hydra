-- The delivered messages whose recipients are still to be emailed about them.
-- A message's row is written with its delivery, and goes once the email is
-- with the emailer, so that a delivery is told of once, whatever stops in
-- between. Deleting a message deletes what is owed for it.
CREATE TABLE "delivery_notices" (
    "post_id" TEXT NOT NULL PRIMARY KEY REFERENCES "posts" ("post_id") ON DELETE CASCADE,
    "owed_since" TEXT NOT NULL
);
