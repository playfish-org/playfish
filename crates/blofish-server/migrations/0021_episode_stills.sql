-- An episode's still (a frame TMDB has for it), shown by players; filled in as series refresh.
ALTER TABLE episodes ADD COLUMN still_url TEXT;
