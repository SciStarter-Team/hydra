-- The days of an all-day session (event::session::SessionDays), as dates
-- ("2026-12-20"), which the Event Finder's day searches compare with the
-- days wanted. NULL for a session held at given hours. The rule that finds
-- them is in Rust, so event::write_instances writes them with each session,
-- and the rows already here are settled at startup
-- (event::settle_session_days): `days_settled` is 0 until they are.
ALTER TABLE event_instances ADD COLUMN first_day TEXT;
ALTER TABLE event_instances ADD COLUMN last_day TEXT;
ALTER TABLE event_instances ADD COLUMN days_settled INTEGER NOT NULL DEFAULT 0;
