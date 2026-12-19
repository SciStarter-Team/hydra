-- The words the finders' index holds, each with how many entries have it:
-- what a search's misspelt words are respelled as (src/search/spelling.rs).
-- An fts5vocab table reads the index itself, so it holds nothing of its own
-- and is never out of step.
CREATE VIRTUAL TABLE entities_fts_vocabulary USING fts5vocab(entities_fts, row);
