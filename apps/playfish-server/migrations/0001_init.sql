-- Playfish keeps only what's its own: how it reaches Blofish, who is signed in, and where
-- each person is in what they watch. The library itself is Blofish's.

CREATE TABLE settings (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);

-- People sign in with their Blofish account; these are Playfish's sessions for them.
CREATE TABLE sessions (
    token       TEXT PRIMARY KEY,
    user_id     INTEGER NOT NULL,   -- the Blofish user id
    username    TEXT NOT NULL,
    role        TEXT NOT NULL,      -- admin | user, as in Blofish
    created_at  TEXT NOT NULL,
    expires_at  TEXT NOT NULL
);

-- Where someone is in a movie, an episode or a track. title, subtitle, poster_url and
-- series_id are copied in when the position is saved, for "Continue watching".
CREATE TABLE progress (
    user_id     INTEGER NOT NULL,
    kind        TEXT NOT NULL,      -- movie | episode | track
    item_id     INTEGER NOT NULL,
    position    REAL NOT NULL,      -- seconds
    duration    REAL NOT NULL,
    watched     INTEGER NOT NULL DEFAULT 0,
    title       TEXT NOT NULL DEFAULT '',
    subtitle    TEXT NOT NULL DEFAULT '',
    poster_url  TEXT,
    series_id   INTEGER,
    updated_at  TEXT NOT NULL,
    PRIMARY KEY (user_id, kind, item_id)
);
CREATE INDEX progress_recent ON progress (user_id, updated_at);
