-- Built-in indexers: sites searched directly with a Cardigann definition.
ALTER TABLE indexers ADD COLUMN kind TEXT NOT NULL DEFAULT 'torznab';   -- 'torznab' | 'definition'
ALTER TABLE indexers ADD COLUMN definition TEXT;                         -- catalog id for kind 'definition'
ALTER TABLE indexers ADD COLUMN settings TEXT NOT NULL DEFAULT '{}';    -- JSON object of definition settings
