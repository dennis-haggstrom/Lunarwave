-- My list: films and shows saved to watch later, per person.
CREATE TABLE my_list (
    user_id  INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind     TEXT NOT NULL,          -- movie | show
    item_id  INTEGER NOT NULL,
    added_at TEXT NOT NULL,
    PRIMARY KEY (user_id, kind, item_id)
);

-- Shows someone follows: a phone notice when a new episode arrives.
CREATE TABLE follows (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    show_id INTEGER NOT NULL,
    since   TEXT NOT NULL,
    PRIMARY KEY (user_id, show_id)
);

-- Thumbs up (1) or down (-1).
CREATE TABLE ratings (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind    TEXT NOT NULL,           -- movie | show
    item_id INTEGER NOT NULL,
    value   INTEGER NOT NULL,
    at      TEXT NOT NULL,
    PRIMARY KEY (user_id, kind, item_id)
);

-- Profile picture (a name from the app's set) and a PIN for switching to
-- this person on shared devices (Argon2 hash).
ALTER TABLE users ADD COLUMN avatar TEXT;
ALTER TABLE users ADD COLUMN pin_hash TEXT;

-- "Previously on…" at the start of an episode, for Skip recap. No row: not
-- looked at yet; NULL times: there is none.
CREATE TABLE episode_recaps (
    episode_id INTEGER PRIMARY KEY REFERENCES episodes(id) ON DELETE CASCADE,
    start_s    REAL,
    end_s      REAL,
    version    INTEGER NOT NULL,
    checked_at TEXT NOT NULL
);
