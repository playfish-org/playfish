-- Requests from these users are approved (and searched for) as soon as they're made.
ALTER TABLE users ADD COLUMN auto_approve INTEGER NOT NULL DEFAULT 0;
