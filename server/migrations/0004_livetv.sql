-- Live TV from an IPTV provider: one source, set by the Keeper in the app.
CREATE TABLE iptv_source (
    id            INTEGER PRIMARY KEY CHECK (id = 1),
    -- m3u: playlist link (+ optional XMLTV link); xtream: server + login.
    mode          TEXT NOT NULL CHECK (mode IN ('m3u', 'xtream')),
    m3u_url       TEXT,
    xmltv_url     TEXT,
    xtream_server TEXT,
    xtream_user   TEXT,
    xtream_pass   TEXT,
    updated_at    TEXT NOT NULL,
    last_refresh  TEXT,
    last_error    TEXT
);

CREATE TABLE channels (
    id         INTEGER PRIMARY KEY,
    -- Stable key from the playlist (tvg-id + name), so favourites survive refreshes.
    key        TEXT NOT NULL UNIQUE,
    number     INTEGER NOT NULL,
    name       TEXT NOT NULL,
    group_name TEXT,
    logo       TEXT,
    epg_id     TEXT,
    stream_url TEXT NOT NULL,
    missing    INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX channels_epg ON channels(epg_id);

CREATE TABLE channel_favourites (
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id INTEGER NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, channel_id)
);

CREATE TABLE programmes (
    id       INTEGER PRIMARY KEY,
    epg_id   TEXT NOT NULL,
    start    INTEGER NOT NULL, -- unix seconds
    stop     INTEGER NOT NULL,
    title    TEXT NOT NULL,
    subtitle TEXT,
    descr    TEXT,
    category TEXT
);
CREATE INDEX programmes_epg_time ON programmes(epg_id, start);
