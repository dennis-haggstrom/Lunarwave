-- Files a conversion took the place of, in the recycle bin until the new
-- version is ready. Only what is noted here is ever deleted by itself.
CREATE TABLE originals (
    id     INTEGER PRIMARY KEY,
    job_id INTEGER NOT NULL,
    job_at TEXT NOT NULL,
    path   TEXT NOT NULL,        -- where it lies in the recycle bin
    stamp  TEXT NOT NULL,        -- its size and time then
    at     TEXT NOT NULL
);
