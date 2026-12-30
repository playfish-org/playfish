-- Explore (Blofish's Discover and requests) and Downloads (their requests on their way) in
-- Playfish, switched on per account; off for users unless an admin turns them on. Admins
-- always have both on their main profile; an account's other profiles follow these.
ALTER TABLE people ADD COLUMN explore INTEGER NOT NULL DEFAULT 0;
ALTER TABLE people ADD COLUMN downloads INTEGER NOT NULL DEFAULT 0;
