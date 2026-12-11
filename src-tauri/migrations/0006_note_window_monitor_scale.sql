-- Preserve the DPI scale used when saving logical window coordinates.
-- The existing monitor_id column stores the monitor's OS name when available.
ALTER TABLE note_windows
  ADD COLUMN scale_factor REAL NOT NULL DEFAULT 1.0 CHECK (scale_factor > 0);

PRAGMA user_version = 6;
