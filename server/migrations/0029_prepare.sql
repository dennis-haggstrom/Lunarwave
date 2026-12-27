-- New films and episodes whose sound and subtitles are still to be checked.
CREATE TABLE preparing (
    kind      TEXT NOT NULL,              -- 'movie' or 'episode'
    item_id   INTEGER NOT NULL,
    since     TEXT NOT NULL,
    -- 1: not in the app yet. 0: a better copy of something that is.
    hidden    INTEGER NOT NULL DEFAULT 1,
    step      TEXT NOT NULL DEFAULT 'waiting',
    subtitles INTEGER NOT NULL DEFAULT 0, -- the subtitle fixer has been here
    done      INTEGER NOT NULL DEFAULT 0,
    note      TEXT NOT NULL DEFAULT '',   -- what could not be put right
    PRIMARY KEY (kind, item_id)
);

CREATE VIEW hidden_movies AS SELECT item_id AS id FROM preparing WHERE kind = 'movie' AND hidden = 1;
CREATE VIEW hidden_episodes AS SELECT item_id AS id FROM preparing WHERE kind = 'episode' AND hidden = 1;
-- Shows with nothing to see yet.
CREATE VIEW hidden_shows AS
    SELECT DISTINCT e.show_id AS id FROM hidden_episodes h JOIN episodes e ON e.id = h.id
    WHERE NOT EXISTS (SELECT 1 FROM episodes x WHERE x.show_id = e.show_id AND x.missing = 0
                      AND x.id NOT IN (SELECT id FROM hidden_episodes));
