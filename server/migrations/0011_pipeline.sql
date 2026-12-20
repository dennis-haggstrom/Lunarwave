-- Small key/value settings (e.g. the Radarr/Sonarr webhook key).
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Release date from TMDB: "Recently added" sorts by it, like the
-- DateCreated = PremiereDate fix on the old Jellyfin.
ALTER TABLE movies ADD COLUMN release_date TEXT;

-- One row per video: how its subtitles measure up against the rules.
CREATE TABLE subtitle_checks (
    path        TEXT PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('movie', 'episode')),
    item_id     INTEGER NOT NULL,
    -- Video and side-file modification times when checked; a change
    -- means the check runs again.
    stamp       TEXT NOT NULL,
    checked_at  TEXT NOT NULL,
    -- ok | embed (only needs embedding or renaming) | missing | problem
    status      TEXT NOT NULL,
    problems    TEXT NOT NULL DEFAULT '[]',
    tracks      TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX subtitle_checks_status ON subtitle_checks(status);
