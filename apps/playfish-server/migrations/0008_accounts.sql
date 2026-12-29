-- Playfish's own accounts: people sign in with a Playfish username and password (they used to sign
-- in with their Blofish account). Someone from then keeps their id (it was their Blofish user id)
-- and everything under it; their password is set the next time they sign in with their Blofish
-- one (password_hash NULL until then). Accounts made in Playfish get the next id up.
ALTER TABLE people ADD COLUMN password_hash TEXT;
CREATE UNIQUE INDEX people_username ON people (username COLLATE NOCASE);
