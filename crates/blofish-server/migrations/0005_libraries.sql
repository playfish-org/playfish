-- Libraries: named collections of root folders of one kind ('movie', 'tv'; music and books later).
-- A title belongs to the library its root folder belongs to, as in Plex. New titles are routed
-- to a library by its rules (see libraries.rs); the default library of a kind takes the rest.
CREATE TABLE libraries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    slug TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,                     -- checked in code, so new kinds need no table rebuild
    icon TEXT NOT NULL DEFAULT 'movies',
    position INTEGER NOT NULL DEFAULT 100,  -- sidebar order, and the order rules are tried in
    is_default INTEGER NOT NULL DEFAULT 0,  -- takes titles no other library's rules match (one per kind)
    anime INTEGER NOT NULL DEFAULT 0,       -- tv: absolute episode numbers for search, import and naming
    quality_profile_id INTEGER REFERENCES quality_profiles(id) ON DELETE SET NULL,
    rules TEXT NOT NULL DEFAULT '[]',       -- JSON [{genres, languages, keywords, certifications}], any rule matches
    built_in INTEGER NOT NULL DEFAULT 0
);

INSERT INTO libraries (name, slug, kind, icon, position, is_default, anime, rules, built_in) VALUES
    ('Movies',              'movies',        'movie', 'movies', 100, 1, 0, '[]', 1),
    ('TV',                  'tv',            'tv',    'tv',     100, 1, 0, '[]', 1),
    ('Anime Movies',        'anime-movies',  'movie', 'star',   10,  0, 0, '[{"genres":["Animation"],"languages":["ja"]}]', 1),
    ('Anime Series',        'anime-series',  'tv',    'star',   10,  0, 1, '[{"genres":["Animation"],"languages":["ja"]}]', 1),
    ('Kids Movies',         'kids-movies',   'movie', 'kids', 20,  0, 0, '[{"genres":["Family"],"certifications":["G","PG","TV-Y","TV-Y7","TV-G"]}]', 1),
    ('Kids TV',             'kids-tv',       'tv',    'kids', 20,  0, 0, '[{"genres":["Kids"]}]', 1),
    ('Documentaries',       'documentaries', 'movie', 'cloud',  30,  0, 0, '[{"genres":["Documentary"]}]', 1),
    ('Concerts & Stand-up', 'concerts',      'movie', 'disc',   25,  0, 0, '[{"genres":["Music"],"keywords":["concert","concert film","live concert","live performance"]},{"keywords":["stand-up comedy","stand up comedy"]}]', 1);

ALTER TABLE root_folders ADD COLUMN library_id INTEGER REFERENCES libraries(id);
UPDATE root_folders SET library_id = (SELECT id FROM libraries WHERE slug = CASE root_folders.media_type WHEN 'tv' THEN 'tv' ELSE 'movies' END);

-- What routing looks at, from TMDB: {"genres": [...], "language": "ja", "keywords": [...], "certification": "PG"}.
-- NULL until looked up (the library_facts task fills it in).
ALTER TABLE movies ADD COLUMN facts TEXT;
ALTER TABLE series ADD COLUMN facts TEXT;

-- Anime: the episode's number counted across all regular seasons.
ALTER TABLE episodes ADD COLUMN absolute_number INTEGER;

-- The library a request goes to when approved (NULL: route by rules).
ALTER TABLE requests ADD COLUMN library_id INTEGER REFERENCES libraries(id) ON DELETE SET NULL;
