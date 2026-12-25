-- Everyone who has signed in to Playfish (they're Blofish accounts; Playfish only learns of them
-- when they sign in), and what each may watch.
CREATE TABLE people (
    user_id     INTEGER PRIMARY KEY,   -- the Blofish user id
    username    TEXT NOT NULL,
    role        TEXT NOT NULL,         -- admin | user, as in Blofish at their last sign-in
    first_seen  TEXT NOT NULL,
    last_seen   TEXT NOT NULL
);

-- Limits for one person (admins have none). No row: no limits.
CREATE TABLE access (
    user_id        INTEGER PRIMARY KEY,
    libraries      TEXT,                -- JSON array of Blofish library ids; NULL: all of them
    max_level      INTEGER NOT NULL DEFAULT 4,   -- 1 little kids, 2 older kids, 3 teens, 4 everything
    allow_unrated  INTEGER NOT NULL DEFAULT 0,   -- titles without an age rating, when limited
    max_quality    TEXT NOT NULL DEFAULT 'original',
    updated_at     TEXT NOT NULL
);
