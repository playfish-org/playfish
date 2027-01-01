-- Music requests: an artist (MusicBrainz id), all its studio albums or the albums chosen.
-- tmdb_id is 0 for them.
ALTER TABLE requests ADD COLUMN mbid TEXT;
ALTER TABLE requests ADD COLUMN albums TEXT;                 -- JSON [{mbid, title}] or NULL = every studio album
CREATE INDEX requests_mbid ON requests(mbid) WHERE mbid IS NOT NULL;
