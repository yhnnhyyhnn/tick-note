-- The initial schema already created app_settings(key, value_json, updated_at).
-- Add the new value column in place so existing preferences and timestamps survive.
ALTER TABLE app_settings
  ADD COLUMN value TEXT NOT NULL DEFAULT '';

UPDATE app_settings
SET value = value_json;

PRAGMA user_version = 7;
