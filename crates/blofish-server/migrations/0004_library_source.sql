-- How each movie / series got into the library: 'user' (added by hand), 'request' (an approved
-- request) or 'scan' (found on disk by the library scan). The scan only removes entries it
-- added itself, once their folder is gone and nobody asked for them.
ALTER TABLE movies ADD COLUMN source TEXT NOT NULL DEFAULT 'user';
ALTER TABLE series ADD COLUMN source TEXT NOT NULL DEFAULT 'user';

UPDATE movies SET source = 'request'
WHERE tmdb_id IN (SELECT tmdb_id FROM requests WHERE media_type = 'movie' AND status != 'declined');
UPDATE series SET source = 'request'
WHERE tmdb_id IN (SELECT tmdb_id FROM requests WHERE media_type = 'tv' AND status != 'declined');

-- Entries the scan added before this column existed: their first "found" event came within a
-- couple of minutes of being added.
UPDATE movies SET source = 'scan'
WHERE source = 'user' AND EXISTS (
    SELECT 1 FROM history h WHERE h.event = 'found' AND h.movie_id = movies.id
      AND abs(julianday(h.created_at) - julianday(movies.added_at)) * 86400 < 120);
UPDATE series SET source = 'scan'
WHERE source = 'user' AND EXISTS (
    SELECT 1 FROM history h WHERE h.event = 'found' AND h.series_id = series.id
      AND abs(julianday(h.created_at) - julianday(series.added_at)) * 86400 < 120);
