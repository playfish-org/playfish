-- Plex sign-in: the plex.tv account a user signs in with (its numeric id). Accounts made by a Plex
-- sign-in have no usable password until an admin sets one.
ALTER TABLE users ADD COLUMN plex_id INTEGER;
ALTER TABLE users ADD COLUMN plex_username TEXT;
CREATE UNIQUE INDEX users_plex_id ON users (plex_id) WHERE plex_id IS NOT NULL;
