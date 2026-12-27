-- A file that a flow has put off isn't started before this time (seconds).
ALTER TABLE jobs ADD COLUMN not_before INTEGER;

-- What flows have noted about files (Set file property, Add tag).
CREATE TABLE file_properties (
    path  TEXT NOT NULL,
    name  TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (path, name)
);
