-- Bug reports from the Debugging tab. Pictures are files in
-- <data>/bug-reports/<report id>/.
CREATE TABLE bug_reports (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    -- Kept when the person is removed (their name stays in user_name).
    user_id     INTEGER REFERENCES users(id) ON DELETE SET NULL,
    user_name   TEXT NOT NULL,
    title       TEXT NOT NULL,
    details     TEXT NOT NULL DEFAULT '',
    area        TEXT NOT NULL,           -- see AREAS in bugs.rs
    device      TEXT NOT NULL DEFAULT '',
    app_build   TEXT NOT NULL DEFAULT '',
    created_at  TEXT NOT NULL,
    -- Set when someone says "still broken" after a fix.
    reopened_at TEXT,
    -- Set when the reporter or the Keeper closed it by hand.
    closed_at   TEXT
);

-- Added later by the reporter or the Keeper.
CREATE TABLE bug_comments (
    id        INTEGER PRIMARY KEY,
    report_id INTEGER NOT NULL REFERENCES bug_reports(id) ON DELETE CASCADE,
    user_name TEXT NOT NULL,
    text      TEXT NOT NULL,
    at        TEXT NOT NULL
);
CREATE INDEX bug_comments_report ON bug_comments(report_id);
