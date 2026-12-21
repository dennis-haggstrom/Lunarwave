-- Film page: the title as art (TMDB logo), the cast with photos.
ALTER TABLE movies ADD COLUMN logo TEXT;
-- JSON: [{"name","character","photo"}], photo = image file name or null.
ALTER TABLE movies ADD COLUMN cast_json TEXT;
-- Which extras pass filled the row in (a higher pass fetches again).
ALTER TABLE movies ADD COLUMN extras_v INTEGER NOT NULL DEFAULT 0;
ALTER TABLE shows ADD COLUMN logo TEXT;
ALTER TABLE shows ADD COLUMN cast_json TEXT;
ALTER TABLE shows ADD COLUMN extras_v INTEGER NOT NULL DEFAULT 0;
