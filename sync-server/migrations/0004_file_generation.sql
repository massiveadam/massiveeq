-- Empty generation retains the key of an existing upload.
ALTER TABLE files ADD COLUMN generation TEXT NOT NULL DEFAULT '';
ALTER TABLE files ADD COLUMN missing INTEGER NOT NULL DEFAULT 0;
