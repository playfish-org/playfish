-- Recordings whose file Playfish encoded itself (one H.264 stream every player takes: a copy of the
-- service's stitched clips has setup data some TVs' decoders refuse). Older ones are encoded again.
ALTER TABLE recordings ADD COLUMN encoded INTEGER NOT NULL DEFAULT 0;
