CREATE TABLE users (
    id            INTEGER PRIMARY KEY,
    name          TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    is_admin      INTEGER NOT NULL DEFAULT 0,
    created_at    TEXT NOT NULL
);

CREATE TABLE sessions (
    token      TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    device     TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE movies (
    id          INTEGER PRIMARY KEY,
    path        TEXT NOT NULL UNIQUE,
    title       TEXT NOT NULL,
    year        INTEGER,
    overview    TEXT,
    tagline     TEXT,
    tmdb_id     INTEGER,
    runtime_min INTEGER,
    rating      REAL,
    genres      TEXT,
    poster      TEXT,
    backdrop    TEXT,
    size_bytes  INTEGER NOT NULL DEFAULT 0,
    added_at    TEXT NOT NULL,
    missing     INTEGER NOT NULL DEFAULT 0,
    matched     INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE progress (
    user_id       INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    movie_id      INTEGER NOT NULL REFERENCES movies(id) ON DELETE CASCADE,
    position_secs REAL NOT NULL DEFAULT 0,
    duration_secs REAL,
    watched       INTEGER NOT NULL DEFAULT 0,
    updated_at    TEXT NOT NULL,
    PRIMARY KEY (user_id, movie_id)
);
