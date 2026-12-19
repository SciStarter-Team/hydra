-- What a language model judged of a finder's weak matches: whether one is
-- about what was searched for (crate::search::relevance). Orrery keeps its
-- own (frontend_finderverdict), judged by the same instructions.
--
-- A verdict counts while `digest` is that of the instructions and of what
-- the model was shown of the project or event; otherwise it's asked again.
-- Every instance keeps them all: a verdict reached on one is sent to the
-- others (search::relevance::Verdicts). Verdicts not judged again within
-- a while are let go, each instance letting its own copies go.
CREATE TABLE finder_verdicts (
    -- The search's terms as one key, however they were typed.
    search TEXT NOT NULL,

    -- The project's or event's id.
    entity_id TEXT NOT NULL,

    -- sha256, in hex, of the instructions, a zero byte, and what the model
    -- was shown.
    digest TEXT NOT NULL,

    on_topic INTEGER NOT NULL CHECK (on_topic IN (0, 1)),

    -- When it was judged.
    judged TEXT NOT NULL,

    PRIMARY KEY (search, entity_id)
) STRICT;

CREATE INDEX finder_verdicts_judged ON finder_verdicts (judged);
