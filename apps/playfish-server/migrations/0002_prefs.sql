-- Each person's playback preferences (languages, subtitles, quality, autoplay), as JSON.
CREATE TABLE prefs (
    user_id     INTEGER PRIMARY KEY,   -- the Blofish user id
    prefs       TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
