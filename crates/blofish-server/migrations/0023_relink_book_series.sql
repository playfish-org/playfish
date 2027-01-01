-- Books took the first of the series Audible lists, which come in no set order ("The Cosmere"
-- for one Mistborn book, "The Mistborn Saga" for the next). Look them up again, with their
-- authors (whose books not on disk carry a series too), now that the series is chosen.
UPDATE books SET linked_at = NULL WHERE file_path IS NOT NULL AND series IS NOT NULL;
UPDATE authors SET refreshed_at = NULL WHERE kind = 'audiobook';
