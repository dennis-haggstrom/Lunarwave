-- Files on their way from the converter into the library, followed until the
-- one that plays is the new one and its sound and subtitles are checked.
CREATE TABLE new_versions (
    id           INTEGER PRIMARY KEY,
    -- The job that makes it. Numbers of jobs are used again once the history
    -- is cleared, so its time counts too.
    job_id       INTEGER NOT NULL,
    job_at       TEXT NOT NULL,
    path         TEXT NOT NULL,           -- the file that is converted
    output       TEXT,                    -- what came out of it
    kind         TEXT NOT NULL,           -- 'movie' or 'episode'
    item_id      INTEGER,                 -- NULL: not in the library (yet)
    folder       TEXT,                    -- its folder's name in the library, from Radarr/Sonarr
    title        TEXT NOT NULL,
    -- waiting | converting | importing | copying | stuck | checking | ready | failed | gone
    state        TEXT NOT NULL DEFAULT 'waiting',
    size         INTEGER,                 -- of the finished file
    seen_size    INTEGER,                 -- of the file in the library, while it is copied
    seen_at      TEXT,                    -- when that last changed
    converted_at TEXT,
    placed_at    TEXT,                    -- the whole file is in the library
    ready_at     TEXT,
    stamp        TEXT,                    -- the file in the library once ready
    note         TEXT NOT NULL DEFAULT '',
    UNIQUE (job_id, job_at)
);
CREATE INDEX new_versions_item ON new_versions(kind, item_id);
