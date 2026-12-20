-- Where each episode's intro and end credits are (found by comparing the
-- sound of episodes of the same season). NULL = not found.
CREATE TABLE episode_markers (
    episode_id    INTEGER PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
    intro_start   REAL,
    intro_end     REAL,
    credits_start REAL,
    version       INTEGER NOT NULL DEFAULT 1,
    checked_at    TEXT NOT NULL
);
