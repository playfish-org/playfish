-- Live TV: reminders that a programme is starting, and recordings of programmes, per profile.
CREATE TABLE livetv_reminders (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL,
    channel_id    TEXT NOT NULL,
    channel_name  TEXT NOT NULL,
    start         INTEGER NOT NULL,   -- Unix seconds
    "end"         INTEGER NOT NULL,
    title         TEXT NOT NULL,
    episode       TEXT,
    added_at      TEXT NOT NULL,
    UNIQUE (user_id, channel_id, start)
);
CREATE TABLE recordings (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL,
    channel_id    TEXT NOT NULL,
    channel_name  TEXT NOT NULL,
    start         INTEGER NOT NULL,
    "end"         INTEGER NOT NULL,
    title         TEXT NOT NULL,
    episode       TEXT,
    summary       TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL,      -- scheduled | recording | done | failed
    path          TEXT,
    size          INTEGER,
    error         TEXT,
    added_at      TEXT NOT NULL,
    UNIQUE (user_id, channel_id, start)
);
