-- Music goes in the library from the files themselves now (MusicBrainz links it afterwards):
-- folders the MusicBrainz-first matching couldn't place get another go.
UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched';
