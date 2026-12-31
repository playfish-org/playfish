-- Live TV: each profile's favourite channels ("pluto-…", "plex-…"), first added first.
CREATE TABLE livetv_favourites (
    user_id     INTEGER NOT NULL,
    channel_id  TEXT NOT NULL,
    added_at    TEXT NOT NULL,
    PRIMARY KEY (user_id, channel_id)
);
