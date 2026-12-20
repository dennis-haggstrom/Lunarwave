-- What each person may use. The Keeper always has everything.
ALTER TABLE users ADD COLUMN can_films INTEGER NOT NULL DEFAULT 1;
ALTER TABLE users ADD COLUMN can_shows INTEGER NOT NULL DEFAULT 1;
ALTER TABLE users ADD COLUMN can_livetv INTEGER NOT NULL DEFAULT 1;
