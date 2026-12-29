-- Playfish's own library, for when there's no Blofish: libraries of media folders, and what the
-- scan found in them. (With Blofish, the library is Blofish's and these stay empty.)

CREATE TABLE media_libraries (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL,          -- movie | tv | music
    position    INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL
);

CREATE TABLE media_folders (
    id          INTEGER PRIMARY KEY,
    library_id  INTEGER NOT NULL REFERENCES media_libraries (id) ON DELETE CASCADE,
    path        TEXT NOT NULL UNIQUE
);

-- A movie: a folder with its video, a loose video, or one video of a folder of them.
CREATE TABLE media_movies (
    id               INTEGER PRIMARY KEY,
    folder_id        INTEGER NOT NULL REFERENCES media_folders (id) ON DELETE CASCADE,
    path             TEXT NOT NULL,     -- its folder (or the video, when it has none of its own)
    file_path        TEXT NOT NULL UNIQUE,
    file_size        INTEGER NOT NULL,
    file_quality     TEXT NOT NULL,
    title            TEXT NOT NULL,
    year             INTEGER,
    overview         TEXT NOT NULL DEFAULT '',
    poster_url       TEXT,
    backdrop_url     TEXT,
    tmdb_id          INTEGER,
    imdb_id          TEXT,
    facts            TEXT,              -- JSON: genres, language, certification
    tmdb_checked_at  TEXT,              -- when TMDB was last asked about it (NULL: not yet, or it failed)
    added_at         TEXT NOT NULL
);
CREATE INDEX media_movies_folder ON media_movies (folder_id);

CREATE TABLE media_series (
    id               INTEGER PRIMARY KEY,
    folder_id        INTEGER NOT NULL REFERENCES media_folders (id) ON DELETE CASCADE,
    path             TEXT NOT NULL UNIQUE,
    title            TEXT NOT NULL,
    year             INTEGER,
    overview         TEXT NOT NULL DEFAULT '',
    poster_url       TEXT,
    backdrop_url     TEXT,
    status           TEXT NOT NULL DEFAULT 'unknown',
    tmdb_id          INTEGER,
    facts            TEXT,
    tmdb_checked_at  TEXT,
    added_at         TEXT NOT NULL
);
CREATE INDEX media_series_folder ON media_series (folder_id);

-- An episode with a file (several episodes may share one file).
CREATE TABLE media_episodes (
    id            INTEGER PRIMARY KEY,
    series_id     INTEGER NOT NULL REFERENCES media_series (id) ON DELETE CASCADE,
    season        INTEGER NOT NULL,
    episode       INTEGER NOT NULL,
    title         TEXT NOT NULL DEFAULT '',
    overview      TEXT NOT NULL DEFAULT '',
    air_date      TEXT,
    still_url     TEXT,
    file_path     TEXT NOT NULL,
    file_size     INTEGER NOT NULL,
    file_quality  TEXT NOT NULL,
    added_at      TEXT NOT NULL,
    UNIQUE (series_id, season, episode)
);

CREATE TABLE media_artists (
    id         INTEGER PRIMARY KEY,
    folder_id  INTEGER NOT NULL REFERENCES media_folders (id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    name_key   TEXT NOT NULL,           -- the name's words, for finding the artist again
    path       TEXT NOT NULL,           -- the artist's folder (or the first album's)
    added_at   TEXT NOT NULL,
    UNIQUE (folder_id, name_key)
);

CREATE TABLE media_albums (
    id         INTEGER PRIMARY KEY,
    artist_id  INTEGER NOT NULL REFERENCES media_artists (id) ON DELETE CASCADE,
    dir        TEXT NOT NULL UNIQUE,
    title      TEXT NOT NULL,
    year       INTEGER,
    added_at   TEXT NOT NULL
);

CREATE TABLE media_tracks (
    id            INTEGER PRIMARY KEY,
    album_id      INTEGER NOT NULL REFERENCES media_albums (id) ON DELETE CASCADE,
    disc          INTEGER NOT NULL DEFAULT 1,
    number        INTEGER NOT NULL DEFAULT 0,
    title         TEXT NOT NULL,
    duration_ms   INTEGER,
    file_path     TEXT NOT NULL UNIQUE,
    file_size     INTEGER NOT NULL,
    file_mtime    INTEGER NOT NULL,
    file_quality  TEXT NOT NULL,
    added_at      TEXT NOT NULL
);
