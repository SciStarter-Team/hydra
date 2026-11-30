-- When a value was deprecated, as orrery's `core_choicevalue.deprecated`
-- (core 0299) says: forms stop offering it, except to a project or event
-- already saved with it, while everything else reads it like any other.
-- Empty for a value forms offer. The hourly copy fills it in for orrery's
-- values.
ALTER TABLE choice_values ADD COLUMN deprecated TEXT;
