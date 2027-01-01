CREATE TABLE settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    data TEXT NOT NULL
);

CREATE TABLE users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('admin', 'user')),
    created_at TEXT NOT NULL
);

CREATE TABLE sessions (
    token TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL
);

CREATE TABLE root_folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    media_type TEXT NOT NULL CHECK (media_type IN ('movie', 'tv'))
);

CREATE TABLE quality_profiles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    qualities TEXT NOT NULL,          -- JSON array of quality ids
    cutoff TEXT NOT NULL,
    upgrade_allowed INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE indexers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    url TEXT NOT NULL,
    api_key TEXT NOT NULL DEFAULT '',
    categories TEXT NOT NULL DEFAULT '[]',
    enabled INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 25,
    last_error TEXT,
    failures INTEGER NOT NULL DEFAULT 0,
    disabled_until TEXT
);

CREATE TABLE movies (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tmdb_id INTEGER NOT NULL UNIQUE,
    imdb_id TEXT,
    title TEXT NOT NULL,
    year INTEGER,
    overview TEXT NOT NULL DEFAULT '',
    poster_url TEXT,
    backdrop_url TEXT,
    monitored INTEGER NOT NULL DEFAULT 1,
    quality_profile_id INTEGER NOT NULL REFERENCES quality_profiles(id),
    root_folder_id INTEGER NOT NULL REFERENCES root_folders(id),
    path TEXT NOT NULL,
    file_path TEXT,
    file_size INTEGER,
    file_quality TEXT,
    file_imported_at TEXT,
    last_search_at TEXT,
    added_at TEXT NOT NULL
);

CREATE TABLE series (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tmdb_id INTEGER NOT NULL UNIQUE,
    tvdb_id INTEGER,
    imdb_id TEXT,
    title TEXT NOT NULL,
    year INTEGER,
    overview TEXT NOT NULL DEFAULT '',
    poster_url TEXT,
    backdrop_url TEXT,
    status TEXT NOT NULL DEFAULT 'unknown',
    monitored INTEGER NOT NULL DEFAULT 1,
    quality_profile_id INTEGER NOT NULL REFERENCES quality_profiles(id),
    root_folder_id INTEGER NOT NULL REFERENCES root_folders(id),
    path TEXT NOT NULL,
    refreshed_at TEXT,
    added_at TEXT NOT NULL
);

CREATE TABLE episodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    series_id INTEGER NOT NULL REFERENCES series(id) ON DELETE CASCADE,
    season INTEGER NOT NULL,
    episode INTEGER NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    overview TEXT NOT NULL DEFAULT '',
    air_date TEXT,
    monitored INTEGER NOT NULL DEFAULT 1,
    file_path TEXT,
    file_size INTEGER,
    file_quality TEXT,
    file_imported_at TEXT,
    last_search_at TEXT,
    UNIQUE (series_id, season, episode)
);

CREATE TABLE downloads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    info_hash TEXT NOT NULL,
    title TEXT NOT NULL,
    guid TEXT,
    indexer TEXT,
    media_type TEXT NOT NULL,
    movie_id INTEGER REFERENCES movies(id) ON DELETE SET NULL,
    series_id INTEGER REFERENCES series(id) ON DELETE SET NULL,
    episode_ids TEXT NOT NULL DEFAULT '[]',
    quality TEXT NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    error TEXT,
    added_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX downloads_status ON downloads(status);
CREATE INDEX downloads_hash ON downloads(info_hash);

CREATE TABLE requests (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_type TEXT NOT NULL,
    tmdb_id INTEGER NOT NULL,
    title TEXT NOT NULL,
    year INTEGER,
    poster_url TEXT,
    seasons TEXT,                     -- JSON array or NULL = all
    status TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX requests_tmdb ON requests(media_type, tmdb_id);

CREATE TABLE history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    event TEXT NOT NULL,
    media_type TEXT,
    movie_id INTEGER,
    series_id INTEGER,
    episode_id INTEGER,
    title TEXT NOT NULL,
    message TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX history_created ON history(created_at);

CREATE TABLE blocklist (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    guid TEXT,
    info_hash TEXT,
    indexer TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE search_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source TEXT NOT NULL,             -- 'hunter', 'manual', 'auto'
    created_at TEXT NOT NULL
);
