-- The music library scan's catalog: every audio file in the music root folders with what its
-- tags say, read once (and again when the file changes). Matching against MusicBrainz works
-- from this, at MusicBrainz's pace, without reading the files again.
CREATE TABLE music_files (
    path TEXT PRIMARY KEY,
    root_folder_id INTEGER NOT NULL REFERENCES root_folders(id) ON DELETE CASCADE,
    top TEXT NOT NULL,               -- the root's top-level folder it's in (an artist, or "Artist - Album")
    album_dir TEXT NOT NULL,         -- the folder holding its album (the top folder for loose files)
    artist_folder INTEGER NOT NULL,  -- 1: top is an artist's folder; 0: top is one album's folder
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    disc INTEGER,
    number INTEGER,
    title TEXT,
    album TEXT,
    album_artist TEXT,
    release_group_mbid TEXT,
    artist_mbid TEXT,
    bit_depth INTEGER,
    sample_rate INTEGER,
    quality TEXT,
    track_id INTEGER REFERENCES tracks(id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'new',   -- new | matched | unmatched
    reason TEXT,                          -- why it's unmatched
    checked_at TEXT,                      -- when matching last looked at it
    added_at TEXT NOT NULL
);
CREATE INDEX music_files_album_dir ON music_files(album_dir);
CREATE INDEX music_files_status ON music_files(status);
CREATE INDEX music_files_track ON music_files(track_id);
