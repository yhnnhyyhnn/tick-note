CREATE TABLE IF NOT EXISTS task_history_metadata (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);

-- Keep only the opaque task ID and fields needed for completion/overdue aggregates.
-- User-authored titles, descriptions, tags, and category names are deliberately excluded.
CREATE TABLE IF NOT EXISTS task_state_history (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  task_id TEXT NOT NULL,
  event_type TEXT NOT NULL CHECK (event_type IN (
    'baseline', 'created', 'status_changed', 'due_date_changed',
    'details_updated', 'deleted', 'restored', 'permanently_deleted'
  )),
  occurred_at INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('todo', 'in_progress', 'completed', 'cancelled')),
  due_at INTEGER,
  completed_at INTEGER,
  archived_at INTEGER,
  deleted_at INTEGER
);

CREATE INDEX IF NOT EXISTS idx_task_state_history_task_time
  ON task_state_history(task_id, occurred_at, sequence);
CREATE INDEX IF NOT EXISTS idx_task_state_history_time
  ON task_state_history(occurred_at, sequence);

INSERT OR IGNORE INTO task_history_metadata (key, value)
VALUES ('tracking_started_at', CAST(strftime('%s', 'now') AS TEXT));

-- Existing rows receive a baseline at migration time. This is a starting point,
-- not a reconstruction of their state before this migration.
INSERT INTO task_state_history (
  id, task_id, event_type, occurred_at, status, due_at, completed_at, archived_at, deleted_at
)
SELECT
  lower(hex(randomblob(16))), task.id, 'baseline',
  CAST((SELECT value FROM task_history_metadata WHERE key = 'tracking_started_at') AS INTEGER),
  task.status, task.due_at, task.completed_at, task.archived_at, task.deleted_at
FROM tasks AS task;

CREATE TRIGGER IF NOT EXISTS task_state_history_after_insert
AFTER INSERT ON tasks
BEGIN
  INSERT INTO task_state_history (
    id, task_id, event_type, occurred_at, status, due_at, completed_at, archived_at, deleted_at
  )
  VALUES (
    lower(hex(randomblob(16))), NEW.id, 'created', NEW.created_at,
    NEW.status, NEW.due_at, NEW.completed_at, NEW.archived_at, NEW.deleted_at
  );
END;

CREATE TRIGGER IF NOT EXISTS task_state_history_after_update
AFTER UPDATE OF status, due_at, completed_at, archived_at, deleted_at ON tasks
WHEN OLD.status IS NOT NEW.status
  OR OLD.due_at IS NOT NEW.due_at
  OR OLD.completed_at IS NOT NEW.completed_at
  OR OLD.archived_at IS NOT NEW.archived_at
  OR OLD.deleted_at IS NOT NEW.deleted_at
BEGIN
  INSERT INTO task_state_history (
    id, task_id, event_type, occurred_at, status, due_at, completed_at, archived_at, deleted_at
  )
  VALUES (
    lower(hex(randomblob(16))), NEW.id,
    CASE
      WHEN OLD.deleted_at IS NOT NEW.deleted_at AND NEW.deleted_at IS NOT NULL THEN 'deleted'
      WHEN OLD.deleted_at IS NOT NEW.deleted_at AND NEW.deleted_at IS NULL THEN 'restored'
      WHEN OLD.status IS NOT NEW.status THEN 'status_changed'
      WHEN OLD.due_at IS NOT NEW.due_at THEN 'due_date_changed'
      ELSE 'details_updated'
    END,
    NEW.updated_at, NEW.status, NEW.due_at, NEW.completed_at, NEW.archived_at, NEW.deleted_at
  );
END;

CREATE TRIGGER IF NOT EXISTS task_state_history_before_delete
BEFORE DELETE ON tasks
BEGIN
  INSERT INTO task_state_history (
    id, task_id, event_type, occurred_at, status, due_at, completed_at, archived_at, deleted_at
  )
  VALUES (
    lower(hex(randomblob(16))), OLD.id, 'permanently_deleted',
    CAST(strftime('%s', 'now') AS INTEGER),
    OLD.status, OLD.due_at, OLD.completed_at, OLD.archived_at, OLD.deleted_at
  );
END;

PRAGMA user_version = 5;
