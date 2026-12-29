-- Subtitles from OpenSubtitles that didn't fit a film: not downloaded again
-- for the same file.
CREATE TABLE subtitle_tried (
    kind    TEXT NOT NULL,     -- 'movie' or 'episode'
    item_id INTEGER NOT NULL,
    stamp   TEXT NOT NULL,     -- size and time of the film when it was tried
    file_id INTEGER NOT NULL,  -- OpenSubtitles' number for it
    PRIMARY KEY (kind, item_id, stamp, file_id)
);
