-- Files left over in album folders become extra tracks of their album now: place them again.
UPDATE music_files SET status = 'new', reason = NULL WHERE status = 'unmatched';
