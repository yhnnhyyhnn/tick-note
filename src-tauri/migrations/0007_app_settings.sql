-- Rebuild the legacy settings table into the canonical v7 shape.
-- v1 already has updated_at; v7 replaces value_json with value while
-- preserving every existing preference and its timestamp.
CREATE TABLE app_settings_v7 (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
INSERT INTO app_settings_v7 (key, value, updated_at)
SELECT key, value_json, updated_at FROM app_settings;
DROP TABLE app_settings;
ALTER TABLE app_settings_v7 RENAME TO app_settings;
PRAGMA user_version = 7;
