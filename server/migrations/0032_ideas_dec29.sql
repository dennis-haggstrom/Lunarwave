-- The rows on somebody's Home: their order, and the ones they turned off (JSON).
ALTER TABLE users ADD COLUMN home_rows TEXT;

-- The picture of a programme, where the guide has one.
ALTER TABLE programmes ADD COLUMN picture TEXT;

-- What the filter in Films and Shows asks about a file. Shows are told by
-- their newest episode.
CREATE TABLE file_formats (
    kind    TEXT NOT NULL,       -- 'movie' or 'show'
    item_id INTEGER NOT NULL,
    source  TEXT NOT NULL,       -- the file it was read from: size and path
    vision  INTEGER NOT NULL DEFAULT 0,
    atmos   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (kind, item_id)
);
