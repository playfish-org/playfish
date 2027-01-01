-- Service keys: an app in front of Blofish (Playfish) calls any route for a person it names, and
-- Blofish checks that person's role. Keys made before are read keys (they only read the library).
ALTER TABLE api_keys ADD COLUMN kind TEXT NOT NULL DEFAULT 'read' CHECK (kind IN ('read', 'service'));
-- The Playfish account a Blofish user is, for service keys (tied the first time a call names it:
-- to the user of the same name, or to a new user).
ALTER TABLE users ADD COLUMN playfish_id INTEGER;
CREATE UNIQUE INDEX users_playfish_id ON users (playfish_id) WHERE playfish_id IS NOT NULL;
