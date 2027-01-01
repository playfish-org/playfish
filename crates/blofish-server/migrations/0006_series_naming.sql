-- "Series" rather than "TV" for the built-in libraries (only where the user hasn't renamed them).
UPDATE libraries SET name = 'Series', slug = 'series', icon = icon WHERE built_in = 1 AND slug = 'tv' AND name = 'TV'
    AND NOT EXISTS (SELECT 1 FROM libraries WHERE slug = 'series' OR name = 'Series' COLLATE NOCASE);
UPDATE libraries SET name = 'Kids Series', slug = 'kids-series' WHERE built_in = 1 AND slug = 'kids-tv' AND name = 'Kids TV'
    AND NOT EXISTS (SELECT 1 FROM libraries WHERE slug = 'kids-series' OR name = 'Kids Series' COLLATE NOCASE);
