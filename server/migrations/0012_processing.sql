-- Processing (what FileFlows did): flows of steps, libraries of watched
-- folders, and the jobs that run a flow on one file.
CREATE TABLE flows (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    steps       TEXT NOT NULL DEFAULT '[]',
    updated_at  TEXT NOT NULL
);

CREATE TABLE libraries (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    path        TEXT NOT NULL,
    flow_id     INTEGER REFERENCES flows(id) ON DELETE SET NULL,
    enabled     INTEGER NOT NULL DEFAULT 0,
    -- radarr | sonarr | NULL: after processing a file here, ask that app
    -- to import it (for a Downloads folder).
    arr         TEXT,
    -- The same folder as Radarr/Sonarr see it, e.g. /downloads.
    arr_path    TEXT,
    -- Minutes a file must sit still before it is touched (still copying).
    settle_min  INTEGER NOT NULL DEFAULT 2,
    updated_at  TEXT NOT NULL
);

CREATE TABLE jobs (
    id          INTEGER PRIMARY KEY,
    library_id  INTEGER REFERENCES libraries(id) ON DELETE SET NULL,
    flow_id     INTEGER REFERENCES flows(id) ON DELETE SET NULL,
    -- flow, or drop_audio:<n> (remove one audio track, copy the rest)
    action      TEXT NOT NULL DEFAULT 'flow',
    path        TEXT NOT NULL,
    -- queued | running | done | skipped | failed | cancelled
    status      TEXT NOT NULL DEFAULT 'queued',
    note        TEXT,
    flows_used  TEXT,
    size_before INTEGER,
    size_after  INTEGER,
    output      TEXT,
    log         TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    started_at  TEXT,
    finished_at TEXT
);
CREATE INDEX jobs_status ON jobs(status, id);
CREATE INDEX jobs_path ON jobs(path);

-- Files already handled, by size and time, so they aren't done twice.
CREATE TABLE processed (
    path  TEXT PRIMARY KEY,
    stamp TEXT NOT NULL,
    at    TEXT NOT NULL
);

-- Commentary check: do a file's audio tracks carry the same sound?
CREATE TABLE audio_checks (
    path       TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    item_id    INTEGER NOT NULL,
    stamp      TEXT NOT NULL,
    status     TEXT NOT NULL,
    detail     TEXT NOT NULL DEFAULT '{}',
    checked_at TEXT NOT NULL
);
