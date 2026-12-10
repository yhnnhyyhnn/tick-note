CREATE TABLE IF NOT EXISTS reminder_snoozes (
  id TEXT PRIMARY KEY NOT NULL,
  source_execution_id TEXT NOT NULL REFERENCES reminder_executions(id) ON DELETE CASCADE,
  snoozed_execution_id TEXT NOT NULL UNIQUE REFERENCES reminder_executions(id) ON DELETE CASCADE,
  scheduled_at INTEGER NOT NULL,
  status TEXT NOT NULL DEFAULT 'pending'
    CHECK (status IN ('pending', 'delivered', 'failed', 'cancelled')),
  created_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_reminder_snooze_active_source
  ON reminder_snoozes(source_execution_id) WHERE status = 'pending';

CREATE INDEX IF NOT EXISTS idx_reminder_snooze_due
  ON reminder_snoozes(status, scheduled_at);

PRAGMA user_version = 3;
