CREATE TABLE shows (
    id          INTEGER PRIMARY KEY,
    path        TEXT NOT NULL UNIQUE,
    title       TEXT NOT NULL,
    year        INTEGER,
    overview    TEXT,
    tmdb_id     INTEGER,
    rating      REAL,
    genres      TEXT,
    poster      TEXT,
    backdrop    TEXT,
    added_at    TEXT NOT NULL,
    missing     INTEGER NOT NULL DEFAULT 0,
    matched     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE episodes (
    id          INTEGER PRIMARY KEY,
    show_id     INTEGER NOT NULL REFERENCES shows(id) ON DELETE CASCADE,
    path        TEXT NOT NULL UNIQUE,
    season      INTEGER NOT NULL,
    episode     INTEGER NOT NULL,
    title       TEXT,
    overview    TEXT,
    still       TEXT,
    runtime_min INTEGER,
    air_date    TEXT,
    size_bytes  INTEGER NOT NULL DEFAULT 0,
    added_at    TEXT NOT NULL,
    missing     INTEGER NOT NULL DEFAULT 0,
    matched     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX episodes_show ON episodes(show_id, season, episode);

CREATE TABLE episode_progress (
    user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    episode_id    INTEGER NOT NULL REFERENCES episodes(id) ON DELETE CASCADE,
    position_secs REAL NOT NULL DEFAULT 0,
    duration_secs REAL,
    watched       INTEGER NOT NULL DEFAULT 0,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (user_id, episode_id)
);
