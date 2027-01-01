-- Folders whose artist couldn't be added because MusicBrainz refused an album search deeper than
-- 500 results (fixed): look at them again.
UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched' AND reason LIKE 'MusicBrainz refused%';
