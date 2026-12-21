-- What happened on the server, newest last (web Activity, phone alerts).
CREATE TABLE activity (
    id      INTEGER PRIMARY KEY,
    at      TEXT NOT NULL,
    -- info | alert (alerts also go to the Keeper's phone)
    level   TEXT NOT NULL DEFAULT 'info',
    -- signin, request, arrived, convert, subtitles, backup, scan, health, people
    kind    TEXT NOT NULL,
    text    TEXT NOT NULL
);
CREATE INDEX activity_level ON activity(level, id);

-- Seconds watched per person, day and item (from the apps' progress saves).
CREATE TABLE watch_time (
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    day     TEXT NOT NULL,
    kind    TEXT NOT NULL,
    item_id INTEGER NOT NULL,
    secs    REAL NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, day, kind, item_id)
);
CREATE INDEX watch_time_day ON watch_time(day);

-- Higher goes first; "Do next" on the web raises it.
ALTER TABLE jobs ADD COLUMN priority INTEGER NOT NULL DEFAULT 0;
