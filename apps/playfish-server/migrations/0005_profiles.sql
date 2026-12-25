-- Profiles, like Plex Home: several viewers on one sign-in, each with their own watch state,
-- lists and preferences. The main profile has the account's id (the Blofish user id); others
-- get negative ids, so they never clash with a Blofish user, and everything kept per person
-- (progress, ratings, watchlist, playlists, prefs, access) is kept per profile.
CREATE TABLE profiles (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER NOT NULL,      -- the Blofish user id it belongs to
    name        TEXT NOT NULL,
    pin_hash    TEXT,                  -- salt$sha256(salt + pin); NULL: no PIN
    color       TEXT NOT NULL DEFAULT '#3cc8c0',
    created_at  TEXT NOT NULL
);
CREATE INDEX profiles_account ON profiles (account_id);

-- The profile a session is watching as (NULL: not picked yet).
ALTER TABLE sessions ADD COLUMN profile_id INTEGER;
