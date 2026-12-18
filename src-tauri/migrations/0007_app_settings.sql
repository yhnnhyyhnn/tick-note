-- The initial schema already created app_settings(key, value_json).
-- Evolve that legacy table in place so existing preferences are preserved.
ALTER TABLE app_settings
  ADD COLUMN value TEXT NOT NULL DEFAULT '';

ALTER TABLE app_settings
  ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;

UPDATE app_settings
SET value = value_json;

PRAGMA user_version = 7;
