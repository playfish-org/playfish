-- Playfish's settings for each Blofish library. No row: everyone may watch it, and it's on Home.
CREATE TABLE library_settings (
    library_id  INTEGER PRIMARY KEY,   -- the Blofish library id
    users       TEXT,                  -- JSON array of account ids who may watch it; NULL: everyone
    on_home     INTEGER NOT NULL DEFAULT 1,   -- its titles on the Home screen
    updated_at  TEXT NOT NULL
);
