-- Subtitle fixes (fetch, sync, embed): one row per attempt, with its log.
CREATE TABLE subtitle_fixes (
    id          INTEGER PRIMARY KEY,
    kind        TEXT NOT NULL,
    item_id     INTEGER NOT NULL,
    path        TEXT NOT NULL,
    -- running | done | missing | skipped | failed
    status      TEXT NOT NULL,
    log         TEXT NOT NULL DEFAULT '',
    started_at  TEXT NOT NULL,
    finished_at TEXT
);
