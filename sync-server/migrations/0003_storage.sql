-- Accounted storage includes profile text and a minimum allocation per file.
ALTER TABLE files ADD COLUMN billed_size INTEGER NOT NULL DEFAULT 0;
ALTER TABLE files ADD COLUMN ready INTEGER NOT NULL DEFAULT 1;
UPDATE files SET billed_size = MAX(size, 65536);
UPDATE users SET bytes = COALESCE((SELECT SUM(billed_size) FROM files WHERE user_id = users.id), 0)
  + COALESCE((SELECT SUM(length(CAST(text AS BLOB))) FROM profiles WHERE user_id = users.id), 0);
CREATE TABLE service_usage (id INTEGER PRIMARY KEY CHECK (id = 1), bytes INTEGER NOT NULL);
INSERT INTO service_usage VALUES (1, (SELECT COALESCE(SUM(bytes), 0) FROM users));
CREATE TRIGGER users_storage_update AFTER UPDATE OF bytes ON users BEGIN
  UPDATE service_usage SET bytes = bytes + NEW.bytes - OLD.bytes WHERE id = 1;
END;
CREATE TRIGGER users_storage_delete AFTER DELETE ON users BEGIN
  UPDATE service_usage SET bytes = bytes - OLD.bytes WHERE id = 1;
END;
CREATE TRIGGER profiles_storage_insert AFTER INSERT ON profiles BEGIN
  UPDATE users SET bytes = bytes + length(CAST(NEW.text AS BLOB)) WHERE id = NEW.user_id;
END;
CREATE TRIGGER profiles_storage_update AFTER UPDATE OF text ON profiles BEGIN
  UPDATE users SET bytes = bytes + length(CAST(NEW.text AS BLOB)) - length(CAST(OLD.text AS BLOB)) WHERE id = NEW.user_id;
END;
CREATE TRIGGER profiles_storage_delete AFTER DELETE ON profiles BEGIN
  UPDATE users SET bytes = bytes - length(CAST(OLD.text AS BLOB)) WHERE id = OLD.user_id;
END;
CREATE TRIGGER files_storage_insert AFTER INSERT ON files BEGIN
  UPDATE users SET bytes = bytes + NEW.billed_size WHERE id = NEW.user_id;
END;
CREATE TRIGGER files_storage_delete AFTER DELETE ON files BEGIN
  UPDATE users SET bytes = bytes - OLD.billed_size WHERE id = OLD.user_id;
END;
-- Retain deleted-account prefixes while storage requests finish.
CREATE TABLE deleted_blob_users (user_id TEXT PRIMARY KEY, deleted_at INTEGER NOT NULL);
CREATE INDEX profiles_age ON profiles(deleted, updated_at);
