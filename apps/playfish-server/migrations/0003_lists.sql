-- Watch state and lists, per person (user_id is the Blofish user id).

-- "Remove from Continue watching" hides an item there until it's played again.
ALTER TABLE progress ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;

-- Ratings out of 10 (shown as five stars in halves).
CREATE TABLE ratings (
    user_id     INTEGER NOT NULL,
    kind        TEXT NOT NULL,       -- movie | series | episode | artist | album
    item_id     INTEGER NOT NULL,
    rating      INTEGER NOT NULL CHECK (rating BETWEEN 1 AND 10),
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (user_id, kind, item_id)
);

CREATE TABLE watchlist (
    user_id     INTEGER NOT NULL,
    kind        TEXT NOT NULL,       -- movie | series
    item_id     INTEGER NOT NULL,
    added_at    TEXT NOT NULL,
    PRIMARY KEY (user_id, kind, item_id)
);

CREATE TABLE playlists (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER NOT NULL,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL,       -- video | music
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);

-- What's in a playlist, in order. title, subtitle and poster_url are copied in when added,
-- so a playlist shows without asking Blofish about every item.
CREATE TABLE playlist_items (
    id           INTEGER PRIMARY KEY,
    playlist_id  INTEGER NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
    position     INTEGER NOT NULL,
    kind         TEXT NOT NULL,      -- movie | episode | track
    item_id      INTEGER NOT NULL,
    parent_id    INTEGER,            -- the series of an episode, the album of a track
    title        TEXT NOT NULL,
    subtitle     TEXT NOT NULL DEFAULT '',
    poster_url   TEXT,
    duration     REAL,
    added_at     TEXT NOT NULL
);
CREATE INDEX playlist_items_order ON playlist_items (playlist_id, position);
