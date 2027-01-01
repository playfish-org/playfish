CREATE INDEX music_files_top ON music_files(top);
-- Folders matched while their artist had no albums yet (an add cut short by a restart): look
-- at them again.
UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched' AND reason LIKE 'not on %MusicBrainz album list';
