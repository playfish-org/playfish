-- Library change log, for other apps (Playfish) to stay in step with the library: one row per
-- title, episode, track, library or root folder that changed, with the latest change number.
-- Written by triggers, so every code path that changes the library is covered.
-- See GET /api/sync and GET /api/events.

CREATE TABLE library_changes (
    entity      TEXT NOT NULL,     -- movie, series, episode, artist, album, track, author, book, library, root_folder
    entity_id   INTEGER NOT NULL,
    parent_id   INTEGER,           -- series, artist, album, author or library it belongs to
    deleted     INTEGER NOT NULL DEFAULT 0,
    seq         INTEGER NOT NULL,
    changed_at  TEXT NOT NULL,
    PRIMARY KEY (entity, entity_id)
);
CREATE INDEX library_changes_seq ON library_changes (seq);

-- n: the latest change number. pruned: changes up to this number may have been forgotten
-- (deletions are kept 30 days), so a client further behind must start over.
CREATE TABLE library_change_seq (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    n       INTEGER NOT NULL,
    pruned  INTEGER NOT NULL
);
INSERT INTO library_change_seq (id, n, pruned) VALUES (1, 0, 0);

CREATE TABLE api_keys (
    id            INTEGER PRIMARY KEY,
    name          TEXT NOT NULL,
    key_hash      TEXT NOT NULL UNIQUE,   -- SHA-256 of the key, hex
    prefix        TEXT NOT NULL,          -- the key's first characters, to tell keys apart
    user_id       INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at    TEXT NOT NULL,
    last_used_at  TEXT
);

-- movies
CREATE TRIGGER movies_changes_insert AFTER INSERT ON movies BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('movie', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER movies_changes_update AFTER UPDATE ON movies
WHEN OLD.tmdb_id IS NOT NEW.tmdb_id
     OR OLD.imdb_id IS NOT NEW.imdb_id
     OR OLD.title IS NOT NEW.title
     OR OLD.year IS NOT NEW.year
     OR OLD.overview IS NOT NEW.overview
     OR OLD.poster_url IS NOT NEW.poster_url
     OR OLD.backdrop_url IS NOT NEW.backdrop_url
     OR OLD.monitored IS NOT NEW.monitored
     OR OLD.quality_profile_id IS NOT NEW.quality_profile_id
     OR OLD.root_folder_id IS NOT NEW.root_folder_id
     OR OLD.path IS NOT NEW.path
     OR OLD.file_path IS NOT NEW.file_path
     OR OLD.file_size IS NOT NEW.file_size
     OR OLD.file_quality IS NOT NEW.file_quality
     OR OLD.file_imported_at IS NOT NEW.file_imported_at
     OR OLD.facts IS NOT NEW.facts
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('movie', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER movies_changes_delete AFTER DELETE ON movies BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('movie', OLD.id, NULL, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- series
CREATE TRIGGER series_changes_insert AFTER INSERT ON series BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('series', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER series_changes_update AFTER UPDATE ON series
WHEN OLD.tmdb_id IS NOT NEW.tmdb_id
     OR OLD.tvdb_id IS NOT NEW.tvdb_id
     OR OLD.imdb_id IS NOT NEW.imdb_id
     OR OLD.title IS NOT NEW.title
     OR OLD.year IS NOT NEW.year
     OR OLD.overview IS NOT NEW.overview
     OR OLD.poster_url IS NOT NEW.poster_url
     OR OLD.backdrop_url IS NOT NEW.backdrop_url
     OR OLD.status IS NOT NEW.status
     OR OLD.monitored IS NOT NEW.monitored
     OR OLD.quality_profile_id IS NOT NEW.quality_profile_id
     OR OLD.root_folder_id IS NOT NEW.root_folder_id
     OR OLD.path IS NOT NEW.path
     OR OLD.facts IS NOT NEW.facts
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('series', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER series_changes_delete AFTER DELETE ON series BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('series', OLD.id, NULL, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- episodes
CREATE TRIGGER episodes_changes_insert AFTER INSERT ON episodes BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('episode', NEW.id, NEW.series_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER episodes_changes_update AFTER UPDATE ON episodes
WHEN OLD.series_id IS NOT NEW.series_id
     OR OLD.season IS NOT NEW.season
     OR OLD.episode IS NOT NEW.episode
     OR OLD.title IS NOT NEW.title
     OR OLD.overview IS NOT NEW.overview
     OR OLD.air_date IS NOT NEW.air_date
     OR OLD.monitored IS NOT NEW.monitored
     OR OLD.file_path IS NOT NEW.file_path
     OR OLD.file_size IS NOT NEW.file_size
     OR OLD.file_quality IS NOT NEW.file_quality
     OR OLD.file_imported_at IS NOT NEW.file_imported_at
     OR OLD.absolute_number IS NOT NEW.absolute_number
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('episode', NEW.id, NEW.series_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER episodes_changes_delete AFTER DELETE ON episodes BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('episode', OLD.id, OLD.series_id, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- artists
CREATE TRIGGER artists_changes_insert AFTER INSERT ON artists BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('artist', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER artists_changes_update AFTER UPDATE ON artists
WHEN OLD.mbid IS NOT NEW.mbid
     OR OLD.name IS NOT NEW.name
     OR OLD.sort_name IS NOT NEW.sort_name
     OR OLD.disambiguation IS NOT NEW.disambiguation
     OR OLD.artist_type IS NOT NEW.artist_type
     OR OLD.country IS NOT NEW.country
     OR OLD.overview IS NOT NEW.overview
     OR OLD.image_url IS NOT NEW.image_url
     OR OLD.backdrop_url IS NOT NEW.backdrop_url
     OR OLD.genres IS NOT NEW.genres
     OR OLD.monitored IS NOT NEW.monitored
     OR OLD.monitor_new IS NOT NEW.monitor_new
     OR OLD.quality_profile_id IS NOT NEW.quality_profile_id
     OR OLD.root_folder_id IS NOT NEW.root_folder_id
     OR OLD.path IS NOT NEW.path
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('artist', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER artists_changes_delete AFTER DELETE ON artists BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('artist', OLD.id, NULL, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- albums
CREATE TRIGGER albums_changes_insert AFTER INSERT ON albums BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('album', NEW.id, NEW.artist_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER albums_changes_update AFTER UPDATE ON albums
WHEN OLD.artist_id IS NOT NEW.artist_id
     OR OLD.mbid IS NOT NEW.mbid
     OR OLD.title IS NOT NEW.title
     OR OLD.disambiguation IS NOT NEW.disambiguation
     OR OLD.album_type IS NOT NEW.album_type
     OR OLD.secondary_types IS NOT NEW.secondary_types
     OR OLD.release_date IS NOT NEW.release_date
     OR OLD.cover_url IS NOT NEW.cover_url
     OR OLD.monitored IS NOT NEW.monitored
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('album', NEW.id, NEW.artist_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER albums_changes_delete AFTER DELETE ON albums BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('album', OLD.id, OLD.artist_id, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- tracks
CREATE TRIGGER tracks_changes_insert AFTER INSERT ON tracks BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('track', NEW.id, NEW.album_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER tracks_changes_update AFTER UPDATE ON tracks
WHEN OLD.album_id IS NOT NEW.album_id
     OR OLD.mbid IS NOT NEW.mbid
     OR OLD.disc IS NOT NEW.disc
     OR OLD.number IS NOT NEW.number
     OR OLD.title IS NOT NEW.title
     OR OLD.duration_ms IS NOT NEW.duration_ms
     OR OLD.file_path IS NOT NEW.file_path
     OR OLD.file_size IS NOT NEW.file_size
     OR OLD.file_quality IS NOT NEW.file_quality
     OR OLD.file_imported_at IS NOT NEW.file_imported_at
     OR OLD.bit_depth IS NOT NEW.bit_depth
     OR OLD.sample_rate IS NOT NEW.sample_rate
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('track', NEW.id, NEW.album_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER tracks_changes_delete AFTER DELETE ON tracks BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('track', OLD.id, OLD.album_id, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- authors
CREATE TRIGGER authors_changes_insert AFTER INSERT ON authors BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('author', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER authors_changes_update AFTER UPDATE ON authors
WHEN OLD.kind IS NOT NEW.kind
     OR OLD.key IS NOT NEW.key
     OR OLD.name IS NOT NEW.name
     OR OLD.sort_name IS NOT NEW.sort_name
     OR OLD.overview IS NOT NEW.overview
     OR OLD.image_url IS NOT NEW.image_url
     OR OLD.monitored IS NOT NEW.monitored
     OR OLD.monitor_new IS NOT NEW.monitor_new
     OR OLD.quality_profile_id IS NOT NEW.quality_profile_id
     OR OLD.root_folder_id IS NOT NEW.root_folder_id
     OR OLD.path IS NOT NEW.path
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('author', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER authors_changes_delete AFTER DELETE ON authors BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('author', OLD.id, NULL, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- books
CREATE TRIGGER books_changes_insert AFTER INSERT ON books BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('book', NEW.id, NEW.author_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER books_changes_update AFTER UPDATE ON books
WHEN OLD.author_id IS NOT NEW.author_id
     OR OLD.key IS NOT NEW.key
     OR OLD.title IS NOT NEW.title
     OR OLD.subtitle IS NOT NEW.subtitle
     OR OLD.series IS NOT NEW.series
     OR OLD.series_position IS NOT NEW.series_position
     OR OLD.release_date IS NOT NEW.release_date
     OR OLD.cover_url IS NOT NEW.cover_url
     OR OLD.overview IS NOT NEW.overview
     OR OLD.narrators IS NOT NEW.narrators
     OR OLD.language IS NOT NEW.language
     OR OLD.runtime_min IS NOT NEW.runtime_min
     OR OLD.monitored IS NOT NEW.monitored
     OR OLD.file_path IS NOT NEW.file_path
     OR OLD.file_size IS NOT NEW.file_size
     OR OLD.file_count IS NOT NEW.file_count
     OR OLD.file_quality IS NOT NEW.file_quality
     OR OLD.file_imported_at IS NOT NEW.file_imported_at
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('book', NEW.id, NEW.author_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER books_changes_delete AFTER DELETE ON books BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('book', OLD.id, OLD.author_id, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- libraries
CREATE TRIGGER libraries_changes_insert AFTER INSERT ON libraries BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('library', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER libraries_changes_update AFTER UPDATE ON libraries
WHEN OLD.name IS NOT NEW.name
     OR OLD.slug IS NOT NEW.slug
     OR OLD.kind IS NOT NEW.kind
     OR OLD.icon IS NOT NEW.icon
     OR OLD.position IS NOT NEW.position
     OR OLD.is_default IS NOT NEW.is_default
     OR OLD.anime IS NOT NEW.anime
     OR OLD.quality_profile_id IS NOT NEW.quality_profile_id
     OR OLD.rules IS NOT NEW.rules
     OR OLD.built_in IS NOT NEW.built_in
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('library', NEW.id, NULL, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER libraries_changes_delete AFTER DELETE ON libraries BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('library', OLD.id, NULL, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;

-- root_folders
CREATE TRIGGER root_folders_changes_insert AFTER INSERT ON root_folders BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('root_folder', NEW.id, NEW.library_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER root_folders_changes_update AFTER UPDATE ON root_folders
WHEN OLD.path IS NOT NEW.path
     OR OLD.media_type IS NOT NEW.media_type
     OR OLD.library_id IS NOT NEW.library_id
BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('root_folder', NEW.id, NEW.library_id, 0, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
CREATE TRIGGER root_folders_changes_delete AFTER DELETE ON root_folders BEGIN
    UPDATE library_change_seq SET n = n + 1 WHERE id = 1;
    INSERT INTO library_changes (entity, entity_id, parent_id, deleted, seq, changed_at)
    VALUES ('root_folder', OLD.id, OLD.library_id, 1, (SELECT n FROM library_change_seq WHERE id = 1), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
    ON CONFLICT (entity, entity_id) DO UPDATE SET
        parent_id = excluded.parent_id, deleted = excluded.deleted, seq = excluded.seq, changed_at = excluded.changed_at;
END;
