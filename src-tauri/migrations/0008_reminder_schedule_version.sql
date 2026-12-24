ALTER TABLE reminders
  ADD COLUMN schedule_version INTEGER NOT NULL DEFAULT 1 CHECK (schedule_version >= 1);

ALTER TABLE reminder_executions
  ADD COLUMN schedule_version INTEGER NOT NULL DEFAULT 1 CHECK (schedule_version >= 1);

PRAGMA user_version = 8;
