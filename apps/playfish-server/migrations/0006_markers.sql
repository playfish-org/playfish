-- Where each file's intro and credits are (found by comparing a season's episodes' sound, or
-- from chapters). A row means the file was looked at; NULLs mean nothing was found.
CREATE TABLE markers (
    file_key       TEXT PRIMARY KEY,   -- path, size and time of the file, hashed
    intro_start    REAL,
    intro_end      REAL,
    credits_start  REAL,
    credits_end    REAL,
    scanned_at     TEXT NOT NULL
);
