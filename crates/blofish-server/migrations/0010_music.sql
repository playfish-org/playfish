-- Music: artists, albums (MusicBrainz release groups) and their tracks, in libraries of kind 'music'.
-- (root_folders.media_type loses its CHECK (movie, tv) in db.rs: that needs foreign keys off,
-- which can't be done inside a migration's transaction.)

CREATE TABLE artists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    mbid TEXT NOT NULL UNIQUE,              -- MusicBrainz artist id
    name TEXT NOT NULL,
    sort_name TEXT NOT NULL DEFAULT '',
    disambiguation TEXT NOT NULL DEFAULT '',
    artist_type TEXT,                       -- Person, Group, Orchestra, ...
    country TEXT,
    overview TEXT NOT NULL DEFAULT '',      -- from Wikipedia
    image_url TEXT,
    backdrop_url TEXT,
    genres TEXT NOT NULL DEFAULT '[]',
    monitored INTEGER NOT NULL DEFAULT 1,
    -- Albums that appear later: 'all' monitors new studio albums, 'none' leaves them alone.
    monitor_new TEXT NOT NULL DEFAULT 'all',
    quality_profile_id INTEGER NOT NULL REFERENCES quality_profiles(id),
    root_folder_id INTEGER NOT NULL REFERENCES root_folders(id),
    path TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'user',    -- user | request | scan, as for movies
    refreshed_at TEXT,
    added_at TEXT NOT NULL
);

CREATE TABLE albums (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    mbid TEXT NOT NULL,                     -- MusicBrainz release group id
    title TEXT NOT NULL,
    disambiguation TEXT NOT NULL DEFAULT '',
    album_type TEXT NOT NULL DEFAULT 'Album',   -- Album | EP | Single | ...
    secondary_types TEXT NOT NULL DEFAULT '[]', -- ["Live"], ["Compilation"], ...
    release_date TEXT,                      -- YYYY, YYYY-MM or YYYY-MM-DD
    cover_url TEXT,
    monitored INTEGER NOT NULL DEFAULT 0,
    release_mbid TEXT,                      -- the release whose track list the album uses
    tracks_refreshed_at TEXT,
    last_search_at TEXT,
    added_at TEXT NOT NULL,
    UNIQUE (artist_id, mbid)
);
CREATE INDEX albums_artist ON albums(artist_id);

CREATE TABLE tracks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    mbid TEXT,                              -- MusicBrainz recording id
    disc INTEGER NOT NULL DEFAULT 1,
    number INTEGER NOT NULL,
    title TEXT NOT NULL,
    duration_ms INTEGER,
    file_path TEXT,
    file_size INTEGER,
    file_quality TEXT,
    file_imported_at TEXT,
    UNIQUE (album_id, disc, number)
);

ALTER TABLE downloads ADD COLUMN artist_id INTEGER REFERENCES artists(id) ON DELETE SET NULL;
ALTER TABLE downloads ADD COLUMN album_ids TEXT NOT NULL DEFAULT '[]';
ALTER TABLE history ADD COLUMN artist_id INTEGER;
ALTER TABLE history ADD COLUMN album_id INTEGER;

INSERT INTO libraries (name, slug, kind, icon, position, is_default, anime, rules, built_in)
SELECT 'Music', 'music', 'music', 'music', 100, 1, 0, '[]', 1
WHERE NOT EXISTS (SELECT 1 FROM libraries WHERE slug = 'music' OR name = 'Music' COLLATE NOCASE);
