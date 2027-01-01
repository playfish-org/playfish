-- When an indexer was added, and when it last answered successfully (search or test).
ALTER TABLE indexers ADD COLUMN added_at TEXT;
ALTER TABLE indexers ADD COLUMN last_ok_at TEXT;
UPDATE indexers SET added_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE added_at IS NULL;
