-- From TMDB, filled in by a background pass (extras.rs): the collection a
-- film belongs to, a trailer (YouTube key) and the age rating.
ALTER TABLE movies ADD COLUMN collection_id INTEGER;
ALTER TABLE movies ADD COLUMN collection_name TEXT;
ALTER TABLE movies ADD COLUMN collection_poster TEXT;
ALTER TABLE movies ADD COLUMN collection_backdrop TEXT;
ALTER TABLE movies ADD COLUMN trailer TEXT;
ALTER TABLE movies ADD COLUMN certification TEXT;
-- Lowest age it is meant for (0 = everyone); NULL = not known.
ALTER TABLE movies ADD COLUMN age INTEGER;
ALTER TABLE movies ADD COLUMN extras_at TEXT;
CREATE INDEX movies_collection ON movies(collection_id);

ALTER TABLE shows ADD COLUMN trailer TEXT;
ALTER TABLE shows ADD COLUMN certification TEXT;
ALTER TABLE shows ADD COLUMN age INTEGER;
ALTER TABLE shows ADD COLUMN extras_at TEXT;

-- Kids profile: only films and shows rated up to this age. NULL = everything.
ALTER TABLE users ADD COLUMN max_age INTEGER;
