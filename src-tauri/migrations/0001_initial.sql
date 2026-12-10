PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS notes (
  id TEXT PRIMARY KEY NOT NULL,
  title TEXT NOT NULL DEFAULT '',
  content TEXT NOT NULL DEFAULT '',
  note_type TEXT NOT NULL DEFAULT 'freeform'
    CHECK (note_type IN ('freeform', 'single_task', 'checklist')),
  color_theme TEXT NOT NULL DEFAULT 'cream',
  opacity REAL NOT NULL DEFAULT 0.94 CHECK (opacity >= 0.25 AND opacity <= 1.0),
  font_size INTEGER NOT NULL DEFAULT 14 CHECK (font_size BETWEEN 10 AND 28),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  archived_at INTEGER,
  deleted_at INTEGER
);

CREATE TABLE IF NOT EXISTS note_windows (
  id TEXT PRIMARY KEY NOT NULL,
  note_id TEXT NOT NULL UNIQUE REFERENCES notes(id) ON DELETE CASCADE,
  x REAL,
  y REAL,
  width REAL NOT NULL DEFAULT 360,
  height REAL NOT NULL DEFAULT 300,
  monitor_id TEXT,
  always_on_top INTEGER NOT NULL DEFAULT 1 CHECK (always_on_top IN (0, 1)),
  is_hidden INTEGER NOT NULL DEFAULT 0 CHECK (is_hidden IN (0, 1)),
  display_mode TEXT NOT NULL DEFAULT 'normal' CHECK (display_mode IN ('normal', 'compact')),
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS categories (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL UNIQUE,
  color TEXT NOT NULL DEFAULT '#7895cf',
  sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY NOT NULL,
  title TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL DEFAULT 'todo'
    CHECK (status IN ('todo', 'in_progress', 'completed', 'cancelled')),
  priority INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 1 AND 4),
  category_id TEXT REFERENCES categories(id) ON DELETE SET NULL,
  due_at INTEGER,
  completed_at INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  archived_at INTEGER,
  deleted_at INTEGER
);

CREATE TABLE IF NOT EXISTS note_tasks (
  note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  sort_order INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (note_id, task_id)
);

CREATE TABLE IF NOT EXISTS tags (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL UNIQUE,
  color TEXT NOT NULL DEFAULT '#9a8bc2'
);

CREATE TABLE IF NOT EXISTS task_tags (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (task_id, tag_id)
);

CREATE TABLE IF NOT EXISTS reminders (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('at_time', 'due_time', 'before_due', 'recurring')),
  trigger_at INTEGER,
  lead_minutes INTEGER,
  recurrence_rule TEXT,
  timezone TEXT NOT NULL DEFAULT 'UTC',
  is_enabled INTEGER NOT NULL DEFAULT 1 CHECK (is_enabled IN (0, 1)),
  next_fire_at INTEGER,
  last_fired_at INTEGER,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS reminder_executions (
  id TEXT PRIMARY KEY NOT NULL,
  reminder_id TEXT NOT NULL REFERENCES reminders(id) ON DELETE CASCADE,
  occurrence_key TEXT NOT NULL,
  scheduled_at INTEGER NOT NULL,
  fired_at INTEGER,
  delivery_status TEXT NOT NULL DEFAULT 'pending'
    CHECK (delivery_status IN ('pending', 'delivered', 'failed', 'skipped')),
  error_code TEXT,
  UNIQUE (reminder_id, occurrence_key)
);

CREATE TABLE IF NOT EXISTS task_events (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  event_type TEXT NOT NULL,
  occurred_at INTEGER NOT NULL,
  payload_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS app_settings (
  key TEXT PRIMARY KEY NOT NULL,
  value_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_notes_updated_at ON notes(updated_at DESC) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_tasks_status_due ON tasks(status, due_at) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_tasks_completed_at ON tasks(completed_at) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_tasks_category ON tasks(category_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_reminders_next_fire ON reminders(next_fire_at) WHERE is_enabled = 1;
CREATE INDEX IF NOT EXISTS idx_task_events_task_time ON task_events(task_id, occurred_at);

PRAGMA user_version = 1;
