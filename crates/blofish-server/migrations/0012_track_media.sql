-- What a track's file holds, for the {MediaInfo …} naming tokens ("24Bit-96kHz").
ALTER TABLE tracks ADD COLUMN bit_depth INTEGER;
ALTER TABLE tracks ADD COLUMN sample_rate INTEGER;
