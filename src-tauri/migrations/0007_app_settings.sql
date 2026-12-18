-- Store application preferences as small, versioned key/value records.
-- Shortcut settings are persisted together so the two actions change atomically.
CREATE TABLE app_settings (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

PRAGMA user_version = 7;
