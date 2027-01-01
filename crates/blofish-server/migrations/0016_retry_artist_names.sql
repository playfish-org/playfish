-- Folders whose artist wasn't found by the folder's name: the tags' artist name is tried too now.
UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched' AND reason LIKE 'no artist called %';
