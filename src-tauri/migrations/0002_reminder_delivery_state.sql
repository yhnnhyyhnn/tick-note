CREATE TABLE IF NOT EXISTS reminder_delivery_state (
  execution_id TEXT PRIMARY KEY NOT NULL REFERENCES reminder_executions(id) ON DELETE CASCADE,
  attempt_count INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count BETWEEN 0 AND 3),
  next_attempt_at INTEGER,
  last_error TEXT,
  updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_reminder_delivery_retry
  ON reminder_delivery_state(next_attempt_at, attempt_count);

-- Recover pending executions left behind if the app exited between scheduling
-- an occurrence and attempting its first notification.
INSERT OR IGNORE INTO reminder_delivery_state
  (execution_id, attempt_count, next_attempt_at, last_error, updated_at)
SELECT id, 0, COALESCE(fired_at, scheduled_at), error_code, COALESCE(fired_at, scheduled_at)
FROM reminder_executions
WHERE delivery_status = 'pending';

-- Existing failures predate persisted retry tracking; keep them terminal rather
-- than unexpectedly replaying notifications after an upgrade.
INSERT OR IGNORE INTO reminder_delivery_state
  (execution_id, attempt_count, next_attempt_at, last_error, updated_at)
SELECT id, 3, NULL, error_code, COALESCE(fired_at, scheduled_at)
FROM reminder_executions
WHERE delivery_status = 'failed';

PRAGMA user_version = 2;
