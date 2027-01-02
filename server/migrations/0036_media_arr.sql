-- Built-in Radarr (films) and Sonarr (shows): indexers, download clients,
-- quality profiles, monitored movies and shows, active download queue,
-- history, blocklist and import exclusions.

CREATE TABLE arr_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE arr_indexers (
    id                INTEGER PRIMARY KEY,
    name              TEXT NOT NULL,
    kind              TEXT NOT NULL CHECK (kind IN ('newznab', 'torznab')),
    url               TEXT NOT NULL,
    api_key           TEXT NOT NULL DEFAULT '',
    categories_movies TEXT NOT NULL DEFAULT '2000,2010,2020,2030,2040,2045,2050,2060',
    categories_shows  TEXT NOT NULL DEFAULT '5000,5010,5020,5030,5040,5045,5050,5070',
    enable_movies     INTEGER NOT NULL DEFAULT 1,
    enable_shows      INTEGER NOT NULL DEFAULT 1,
    enable_rss        INTEGER NOT NULL DEFAULT 1,
    enable_search     INTEGER NOT NULL DEFAULT 1,
    priority          INTEGER NOT NULL DEFAULT 25,
    min_seeders       INTEGER NOT NULL DEFAULT 1,
    enabled           INTEGER NOT NULL DEFAULT 1,
    last_error        TEXT,
    last_sync_at      TEXT,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);

CREATE TABLE arr_clients (
    id               INTEGER PRIMARY KEY,
    name             TEXT NOT NULL,
    kind             TEXT NOT NULL CHECK (kind IN ('sabnzbd', 'nzbget', 'qbittorrent', 'transmission')),
    url              TEXT NOT NULL,
    api_key          TEXT NOT NULL DEFAULT '',
    username         TEXT NOT NULL DEFAULT '',
    password         TEXT NOT NULL DEFAULT '',
    category_movies  TEXT NOT NULL DEFAULT 'movies',
    category_shows   TEXT NOT NULL DEFAULT 'tv',
    remote_path      TEXT NOT NULL DEFAULT '',
    local_path       TEXT NOT NULL DEFAULT '',
    priority         INTEGER NOT NULL DEFAULT 1,
    remove_completed INTEGER NOT NULL DEFAULT 1,
    enabled          INTEGER NOT NULL DEFAULT 1,
    last_error       TEXT,
    created_at       TEXT NOT NULL,
    updated_at       TEXT NOT NULL
);

CREATE TABLE arr_quality_profiles (
    id                  INTEGER PRIMARY KEY,
    name                TEXT NOT NULL UNIQUE,
    allowed_qualities   TEXT NOT NULL,
    cutoff_quality      TEXT NOT NULL,
    upgrade_allowed     INTEGER NOT NULL DEFAULT 1,
    min_score           INTEGER NOT NULL DEFAULT 0,
    cutoff_score        INTEGER NOT NULL DEFAULT 1000,
    preferred_words     TEXT NOT NULL DEFAULT '[]',
    blocked_words       TEXT NOT NULL DEFAULT '[]',
    min_size_mb_per_min REAL NOT NULL DEFAULT 0,
    max_size_mb_per_min REAL NOT NULL DEFAULT 0,
    is_default          INTEGER NOT NULL DEFAULT 0,
    updated_at          TEXT NOT NULL
);

CREATE TABLE arr_movies (
    id                   INTEGER PRIMARY KEY,
    tmdb_id              INTEGER NOT NULL UNIQUE,
    imdb_id              TEXT,
    title                TEXT NOT NULL,
    year                 INTEGER,
    overview             TEXT,
    poster_path          TEXT,
    backdrop_path        TEXT,
    release_date         TEXT,
    cinema_date          TEXT,
    digital_date         TEXT,
    runtime_min          INTEGER,
    monitored            INTEGER NOT NULL DEFAULT 1,
    quality_profile_id   INTEGER REFERENCES arr_quality_profiles(id) ON DELETE SET NULL,
    root_folder          TEXT NOT NULL DEFAULT '',
    minimum_availability TEXT NOT NULL DEFAULT 'released' CHECK (minimum_availability IN ('announced', 'in_cinemas', 'released')),
    status               TEXT NOT NULL DEFAULT 'missing',
    has_file             INTEGER NOT NULL DEFAULT 0,
    file_path            TEXT,
    current_quality      TEXT,
    current_score        INTEGER NOT NULL DEFAULT 0,
    size_bytes           INTEGER NOT NULL DEFAULT 0,
    added_at             TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    last_searched_at     TEXT
);
CREATE INDEX arr_movies_monitored ON arr_movies(monitored, has_file);

CREATE TABLE arr_shows (
    id                  INTEGER PRIMARY KEY,
    tmdb_id             INTEGER NOT NULL UNIQUE,
    tvdb_id             INTEGER,
    imdb_id             TEXT,
    title               TEXT NOT NULL,
    year                INTEGER,
    overview            TEXT,
    poster_path         TEXT,
    backdrop_path       TEXT,
    first_air_date      TEXT,
    network             TEXT,
    show_status         TEXT,
    monitored           INTEGER NOT NULL DEFAULT 1,
    monitor_new_seasons INTEGER NOT NULL DEFAULT 1,
    season_folder       INTEGER NOT NULL DEFAULT 1,
    quality_profile_id  INTEGER REFERENCES arr_quality_profiles(id) ON DELETE SET NULL,
    root_folder         TEXT NOT NULL DEFAULT '',
    added_at            TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    last_searched_at    TEXT
);
CREATE INDEX arr_shows_monitored ON arr_shows(monitored);

CREATE TABLE arr_seasons (
    id            INTEGER PRIMARY KEY,
    show_id       INTEGER NOT NULL REFERENCES arr_shows(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL,
    monitored     INTEGER NOT NULL DEFAULT 1,
    UNIQUE (show_id, season_number)
);

CREATE TABLE arr_episodes (
    id              INTEGER PRIMARY KEY,
    show_id         INTEGER NOT NULL REFERENCES arr_shows(id) ON DELETE CASCADE,
    season_number   INTEGER NOT NULL,
    episode_number  INTEGER NOT NULL,
    title           TEXT,
    overview        TEXT,
    air_date        TEXT,
    monitored       INTEGER NOT NULL DEFAULT 1,
    has_file        INTEGER NOT NULL DEFAULT 0,
    file_path       TEXT,
    current_quality TEXT,
    current_score   INTEGER NOT NULL DEFAULT 0,
    size_bytes      INTEGER NOT NULL DEFAULT 0,
    UNIQUE (show_id, season_number, episode_number)
);
CREATE INDEX arr_episodes_show_season ON arr_episodes(show_id, season_number);

CREATE TABLE arr_downloads (
    id              INTEGER PRIMARY KEY,
    client_id       INTEGER REFERENCES arr_clients(id) ON DELETE SET NULL,
    external_id     TEXT NOT NULL DEFAULT '',
    kind            TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb_id         INTEGER NOT NULL,
    title           TEXT NOT NULL,
    movie_id        INTEGER REFERENCES arr_movies(id) ON DELETE SET NULL,
    show_id         INTEGER REFERENCES arr_shows(id) ON DELETE SET NULL,
    season_number   INTEGER,
    episode_numbers TEXT NOT NULL DEFAULT '[]',
    release_title   TEXT NOT NULL,
    indexer_name    TEXT NOT NULL DEFAULT '',
    protocol        TEXT NOT NULL DEFAULT 'usenet' CHECK (protocol IN ('usenet', 'torrent')),
    quality         TEXT NOT NULL DEFAULT '',
    score           INTEGER NOT NULL DEFAULT 0,
    size_bytes      INTEGER NOT NULL DEFAULT 0,
    size_left       INTEGER NOT NULL DEFAULT 0,
    progress        REAL NOT NULL DEFAULT 0,
    status          TEXT NOT NULL DEFAULT 'queued',
    output_path     TEXT,
    error           TEXT,
    grabbed_at      TEXT NOT NULL,
    completed_at    TEXT,
    imported_at     TEXT,
    updated_at      TEXT NOT NULL
);
CREATE INDEX arr_downloads_status ON arr_downloads(status);
CREATE INDEX arr_downloads_item ON arr_downloads(kind, tmdb_id);

CREATE TABLE arr_history (
    id              INTEGER PRIMARY KEY,
    kind            TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb_id         INTEGER NOT NULL,
    title           TEXT NOT NULL,
    season_number   INTEGER,
    episode_number  INTEGER,
    event_type      TEXT NOT NULL,
    release_title   TEXT NOT NULL DEFAULT '',
    quality         TEXT NOT NULL DEFAULT '',
    score           INTEGER NOT NULL DEFAULT 0,
    indexer_name    TEXT NOT NULL DEFAULT '',
    download_client TEXT NOT NULL DEFAULT '',
    file_path       TEXT,
    details         TEXT,
    created_at      TEXT NOT NULL
);
CREATE INDEX arr_history_created ON arr_history(created_at DESC);

CREATE TABLE arr_blocklist (
    id            INTEGER PRIMARY KEY,
    kind          TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb_id       INTEGER NOT NULL,
    title         TEXT NOT NULL,
    release_title TEXT NOT NULL,
    indexer_name  TEXT NOT NULL DEFAULT '',
    protocol      TEXT NOT NULL DEFAULT 'usenet',
    quality       TEXT NOT NULL DEFAULT '',
    reason        TEXT NOT NULL DEFAULT '',
    created_at    TEXT NOT NULL,
    UNIQUE (kind, tmdb_id, release_title)
);

CREATE TABLE arr_exclusions (
    id         INTEGER PRIMARY KEY,
    kind       TEXT NOT NULL CHECK (kind IN ('movie', 'show')),
    tmdb_id    INTEGER NOT NULL,
    title      TEXT NOT NULL,
    year       INTEGER,
    created_at TEXT NOT NULL,
    UNIQUE (kind, tmdb_id)
);
