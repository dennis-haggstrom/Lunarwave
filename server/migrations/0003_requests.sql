-- Requests for films and shows that are not in the library yet,
-- handed on to Radarr (films) or Sonarr (shows).
CREATE TABLE requests (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb_id     INTEGER NOT NULL,
    title       TEXT NOT NULL,
    year        INTEGER,
    overview    TEXT,
    poster_path TEXT,
    backdrop_path TEXT,
    -- requested: saved, not sent yet; sent: Radarr/Sonarr has it;
    -- available: it is in the Lunarwave library; failed: see error.
    status      TEXT NOT NULL DEFAULT 'requested',
    error       TEXT,
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    available_at TEXT,
    -- When the requester was told it arrived.
    seen_at     TEXT,
    UNIQUE (kind, tmdb_id)
);
CREATE INDEX requests_user ON requests(user_id);
