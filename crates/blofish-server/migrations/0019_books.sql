-- Books and audiobooks: authors and their books, in libraries of kind 'book' (ebooks) or
-- 'audiobook'. An author belongs to one kind (an author with ebooks and audiobooks is in each
-- library once). Keys: Audible ASINs for audiobooks, OpenLibrary keys for ebooks, "local:…"
-- for what's only known from the files (until it's linked).
CREATE TABLE authors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,                     -- book | audiobook
    key TEXT NOT NULL,
    name TEXT NOT NULL,
    sort_name TEXT NOT NULL DEFAULT '',
    overview TEXT NOT NULL DEFAULT '',
    image_url TEXT,
    monitored INTEGER NOT NULL DEFAULT 0,
    monitor_new TEXT NOT NULL DEFAULT 'none',   -- all: new books are wanted as they appear
    quality_profile_id INTEGER NOT NULL REFERENCES quality_profiles(id),
    root_folder_id INTEGER NOT NULL REFERENCES root_folders(id),
    path TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT 'user',
    refreshed_at TEXT,
    added_at TEXT NOT NULL,
    UNIQUE (kind, key)
);

CREATE TABLE books (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    author_id INTEGER NOT NULL REFERENCES authors(id) ON DELETE CASCADE,
    key TEXT NOT NULL,                      -- ASIN / OpenLibrary work key / local:…
    title TEXT NOT NULL,
    subtitle TEXT NOT NULL DEFAULT '',
    series TEXT,
    series_position TEXT,
    release_date TEXT,
    cover_url TEXT,
    overview TEXT NOT NULL DEFAULT '',
    narrators TEXT NOT NULL DEFAULT '[]',
    language TEXT,
    runtime_min INTEGER,
    monitored INTEGER NOT NULL DEFAULT 0,
    -- What's on disk: the ebook file, or the audiobook's folder (one or more audio files).
    file_path TEXT,
    file_size INTEGER,
    file_count INTEGER,
    file_quality TEXT,
    file_imported_at TEXT,
    last_search_at TEXT,
    linked_at TEXT,                         -- when Audible / OpenLibrary was last asked about it
    added_at TEXT NOT NULL,
    UNIQUE (author_id, key)
);
CREATE INDEX books_author ON books(author_id);

-- The book scan's catalog, as music_files is for music: every book file in the book and
-- audiobook root folders with what its name and tags say.
CREATE TABLE book_files (
    path TEXT PRIMARY KEY,
    root_folder_id INTEGER NOT NULL REFERENCES root_folders(id) ON DELETE CASCADE,
    book_dir TEXT NOT NULL,                 -- the folder that is one book (an ebook file alone: the file)
    size INTEGER NOT NULL,
    mtime INTEGER NOT NULL,
    title TEXT,
    author TEXT,
    narrator TEXT,
    asin TEXT,
    quality TEXT,
    book_id INTEGER REFERENCES books(id) ON DELETE SET NULL,
    status TEXT NOT NULL DEFAULT 'new',     -- new | matched | unmatched
    reason TEXT,
    added_at TEXT NOT NULL
);
CREATE INDEX book_files_dir ON book_files(book_dir);
CREATE INDEX book_files_status ON book_files(status);

ALTER TABLE downloads ADD COLUMN author_id INTEGER REFERENCES authors(id) ON DELETE SET NULL;
ALTER TABLE downloads ADD COLUMN book_id INTEGER REFERENCES books(id) ON DELETE SET NULL;
ALTER TABLE history ADD COLUMN author_id INTEGER;
ALTER TABLE history ADD COLUMN book_id INTEGER;

INSERT INTO libraries (name, slug, kind, icon, position, is_default, anime, rules, built_in)
SELECT 'Audiobooks', 'audiobooks', 'audiobook', 'headphones', 110, 1, 0, '[]', 1
WHERE NOT EXISTS (SELECT 1 FROM libraries WHERE slug = 'audiobooks' OR name = 'Audiobooks' COLLATE NOCASE);
INSERT INTO libraries (name, slug, kind, icon, position, is_default, anime, rules, built_in)
SELECT 'Books', 'books', 'book', 'book', 120, 1, 0, '[]', 1
WHERE NOT EXISTS (SELECT 1 FROM libraries WHERE slug = 'books' OR name = 'Books' COLLATE NOCASE);
