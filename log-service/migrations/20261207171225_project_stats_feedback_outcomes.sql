-- What the people who went to a project's site said they did then, as
-- orrery's joins record it: joined, didn't join, or haven't said; and how
-- many who didn't join gave each reason the dashboard offers, as a JSON
-- object from reason code to count. The feedback is no longer compared with
-- other projects', so its distributions go.
DROP TABLE project_stats_feedback;

CREATE TABLE project_stats_feedback (
    project_id TEXT PRIMARY KEY,
    joined INTEGER NOT NULL,
    did_not_join INTEGER NOT NULL,
    unsaid INTEGER NOT NULL,
    reasons TEXT NOT NULL
) STRICT;

DELETE FROM project_stats_distributions WHERE series LIKE 'feedback:%';

-- Visits now count people, dated by their first click through, so the
-- snapshot is rebuilt at once rather than at the next 2am.
DELETE FROM project_stats_snapshot;
