use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

pub struct DbState(pub Mutex<Connection>, pub std::path::PathBuf);

pub const CURRENT_SCHEMA_VERSION: i64 = 8;

fn apply_migration(connection: &Connection, sql: &str) -> rusqlite::Result<()> {
    connection.execute_batch("BEGIN IMMEDIATE;")?;
    if let Err(error) = connection.execute_batch(sql) {
        let _ = connection.execute_batch("ROLLBACK;");
        return Err(error);
    }
    if let Err(error) = connection.execute_batch("COMMIT;") {
        let _ = connection.execute_batch("ROLLBACK;");
        return Err(error);
    }
    Ok(())
}

pub fn migrate(connection: &Connection) -> rusqlite::Result<()> {
    // SQLite ignores attempts to change foreign_keys while a transaction is
    // active, so enable enforcement before applying transactional migrations.
    connection.pragma_update(None, "foreign_keys", "ON")?;
    let mut version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version > CURRENT_SCHEMA_VERSION {
        return Err(rusqlite::Error::InvalidParameterName(format!(
            "Unsupported database schema version: {version}"
        )));
    }
    if version < 1 {
        apply_migration(connection, include_str!("../migrations/0001_initial.sql"))?;
        version = 1;
    }
    if version < 2 {
        apply_migration(connection, include_str!("../migrations/0002_reminder_delivery_state.sql"))?;
        version = 2;
    }
    if version < 3 {
        apply_migration(connection, include_str!("../migrations/0003_reminder_snooze.sql"))?;
        version = 3;
    }
    if version < 4 {
        apply_migration(connection, include_str!("../migrations/0004_note_categories_tags.sql"))?;
        version = 4;
    }
    if version < 5 {
        apply_migration(connection, include_str!("../migrations/0005_task_state_history.sql"))?;
        version = 5;
    }
    if version < 6 {
        apply_migration(connection, include_str!("../migrations/0006_note_window_monitor_scale.sql"))?;
        version = 6;
    }
    if version < 7 {
        apply_migration(connection, include_str!("../migrations/0007_app_settings.sql"))?;
        version = 7;
    }
    if version < 8 {
        apply_migration(connection, include_str!("../migrations/0008_reminder_schedule_version.sql"))?;
    }
    Ok(())
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    migrate(&connection)?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;



    #[test]
    fn failed_migration_rolls_back_schema_changes_and_user_version() {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.execute_batch(
            "CREATE TABLE existing (id INTEGER PRIMARY KEY); PRAGMA user_version = 1;",
        ).expect("baseline schema should initialize");

        let error = apply_migration(
            &connection,
            "ALTER TABLE existing ADD COLUMN partial TEXT;
             INSERT INTO missing_table (id) VALUES (1);
             PRAGMA user_version = 2;",
        ).expect_err("migration should fail after its first schema change");
        assert!(error.to_string().contains("missing_table"));

        let column_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('existing') WHERE name = 'partial'",
            [],
            |row| row.get(0),
        ).expect("column metadata should be queryable");
        let version: i64 = connection.query_row(
            "PRAGMA user_version",
            [],
            |row| row.get(0),
        ).expect("schema version should be readable");
        assert_eq!(column_count, 0, "failed migration must roll back its DDL");
        assert_eq!(version, 1, "failed migration must preserve the previous schema version");
    }

    #[test]
    fn upgrades_existing_v1_database_without_losing_data() {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.execute_batch(include_str!("../migrations/0001_initial.sql"))
            .expect("v1 schema should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('legacy-task', 'Keep this task', 1, 1)",
            [],
        ).expect("legacy task should be inserted");
        connection.execute(
            "INSERT INTO app_settings (key, value_json, updated_at) VALUES ('legacy.preference', '{\"theme\":\"cream\"}', 1)",
            [],
        ).expect("legacy setting should be inserted");

        migrate(&connection).expect("v1 database should migrate");
        migrate(&connection).expect("migration should be idempotent");

        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version should be readable");
        let title: String = connection.query_row(
            "SELECT title FROM tasks WHERE id = 'legacy-task'", [], |row| row.get(0),
        ).expect("legacy row should remain");
        let table_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'reminder_delivery_state'",
            [], |row| row.get(0),
        ).expect("migration table should be queryable");
        let snooze_table_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'reminder_snoozes'",
            [], |row| row.get(0),
        ).expect("snooze table should be queryable");
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        assert_eq!(title, "Keep this task");
        assert_eq!(table_count, 1);
        assert_eq!(snooze_table_count, 1);
        let migrated_setting: String = connection.query_row(
            "SELECT value FROM app_settings WHERE key = 'legacy.preference'",
            [],
            |row| row.get(0),
        ).expect("legacy app setting should be migrated");
        assert_eq!(migrated_setting, "{\"theme\":\"cream\"}");
        let scale_factor_column_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('note_windows') WHERE name = 'scale_factor'",
            [], |row| row.get(0),
        ).expect("note window scale column should be queryable");
        assert_eq!(scale_factor_column_count, 1);
        let note_tags_table_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'note_tags'",
            [], |row| row.get(0),
        ).expect("note tag table should be queryable");
        assert_eq!(note_tags_table_count, 1);
        let settings_table_count: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'app_settings'",
            [], |row| row.get(0),
        ).expect("app settings table should be queryable");
        assert_eq!(settings_table_count, 1);
    }

    #[test]
    fn rejects_database_from_a_newer_schema_version() {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION + 1)
            .expect("schema version should be set");
        assert!(migrate(&connection).is_err());
    }

    #[test]
    fn deleting_a_note_cascades_window_and_note_links_but_not_tasks() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('note-1', 'Note', 1, 1)",
            [],
        ).expect("note should be inserted");
        connection.execute(
            "INSERT INTO note_windows (id, note_id, updated_at) VALUES ('window-1', 'note-1', 1)",
            [],
        ).expect("note window should be inserted");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('task-1', 'Task', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO note_tasks (note_id, task_id, sort_order) VALUES ('note-1', 'task-1', 0)",
            [],
        ).expect("note task link should be inserted");

        connection.execute("DELETE FROM notes WHERE id = 'note-1'", [])
            .expect("note should be deleted");
        let windows: i64 = connection.query_row(
            "SELECT COUNT(*) FROM note_windows WHERE note_id = 'note-1'",
            [], |row| row.get(0),
        ).expect("window count should be readable");
        let links: i64 = connection.query_row(
            "SELECT COUNT(*) FROM note_tasks WHERE note_id = 'note-1'",
            [], |row| row.get(0),
        ).expect("note-task link count should be readable");
        let tasks: i64 = connection.query_row(
            "SELECT COUNT(*) FROM tasks WHERE id = 'task-1'",
            [], |row| row.get(0),
        ).expect("task count should be readable");
        assert_eq!(windows, 0, "deleting a note should remove its window state");
        assert_eq!(links, 0, "deleting a note should remove its note-task links");
        assert_eq!(tasks, 1, "deleting a note must not delete its tasks");
    }

    #[test]
    fn note_category_and_tag_links_cascade_without_deleting_notes() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute("INSERT INTO categories (id, name, created_at, updated_at) VALUES ('cat-1', 'Work', 1, 1)", []).unwrap();
        connection.execute("INSERT INTO tags (id, name, color) VALUES ('tag-1', 'Focus', '#9a8bc2')", []).unwrap();
        connection.execute("INSERT INTO notes (id, title, created_at, updated_at, category_id) VALUES ('note-1', 'Note', 1, 1, 'cat-1')", []).unwrap();
        connection.execute("INSERT INTO note_tags (note_id, tag_id) VALUES ('note-1', 'tag-1')", []).unwrap();
        connection.execute("DELETE FROM categories WHERE id = 'cat-1'", []).unwrap();
        let category: Option<String> = connection.query_row("SELECT category_id FROM notes WHERE id = 'note-1'", [], |row| row.get(0)).unwrap();
        assert_eq!(category, None, "category deletion should unassign notes");
        connection.execute("INSERT INTO notes (id, title, created_at, updated_at) VALUES ('note-2', 'Second', 1, 1)", []).unwrap();
        connection.execute("INSERT INTO note_tags (note_id, tag_id) VALUES ('note-2', 'tag-1')", []).unwrap();
        connection.execute("DELETE FROM tags WHERE id = 'tag-1'", []).unwrap();
        let remaining: i64 = connection.query_row("SELECT COUNT(*) FROM note_tags", [], |row| row.get(0)).unwrap();
        let notes: i64 = connection.query_row("SELECT COUNT(*) FROM notes", [], |row| row.get(0)).unwrap();
        assert_eq!(remaining, 0, "tag deletion should remove note-tag links");
        assert_eq!(notes, 2, "deleting category or tag must not delete notes");
    }

    #[test]
    fn upgrades_existing_v3_database_and_preserves_notes_and_tasks() {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.execute_batch(include_str!("../migrations/0001_initial.sql")).unwrap();
        connection.execute_batch(include_str!("../migrations/0002_reminder_delivery_state.sql")).unwrap();
        connection.execute_batch(include_str!("../migrations/0003_reminder_snooze.sql")).unwrap();
        connection.execute("INSERT INTO notes (id, title, content, created_at, updated_at) VALUES ('legacy-note', 'Keep note', 'Keep content', 1, 1)", []).unwrap();
        connection.execute("INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('legacy-task-v3', 'Keep task', 1, 1)", []).unwrap();

        migrate(&connection).expect("v3 database should migrate to current schema");
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        let note: (String, String, Option<String>) = connection.query_row(
            "SELECT title, content, category_id FROM notes WHERE id = 'legacy-note'",
            [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        let task_title: String = connection.query_row(
            "SELECT title FROM tasks WHERE id = 'legacy-task-v3'", [], |row| row.get(0),
        ).unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        assert_eq!(note, ("Keep note".to_string(), "Keep content".to_string(), None));
        assert_eq!(task_title, "Keep task");
    }

    #[test]
    fn note_tag_links_are_unique_and_cascade_when_note_is_deleted() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute("INSERT INTO tags (id, name, color) VALUES ('tag-unique', 'Unique', '#9a8bc2')", []).unwrap();
        connection.execute("INSERT INTO notes (id, title, created_at, updated_at) VALUES ('note-unique', 'Note', 1, 1)", []).unwrap();
        connection.execute("INSERT INTO note_tags (note_id, tag_id) VALUES ('note-unique', 'tag-unique')", []).unwrap();
        assert!(connection.execute("INSERT INTO note_tags (note_id, tag_id) VALUES ('note-unique', 'tag-unique')", []).is_err());
        connection.execute("DELETE FROM notes WHERE id = 'note-unique'", []).unwrap();
        let links: i64 = connection.query_row("SELECT COUNT(*) FROM note_tags", [], |row| row.get(0)).unwrap();
        assert_eq!(links, 0);
    }

    #[test]
    fn initializes_versioned_schema() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version should be readable");
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
    }



    #[test]
    fn deleting_a_tag_cascades_only_its_task_links() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tags (id, name, color) VALUES ('tag-1', 'Planning', '#9a8bc2')",
            [],
        ).expect("tag should be inserted");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('task-1', 'Example', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO task_tags (task_id, tag_id) VALUES ('task-1', 'tag-1')",
            [],
        ).expect("task tag link should be inserted");

        connection.execute("DELETE FROM tags WHERE id = 'tag-1'", [])
            .expect("tag should be deleted");
        let remaining: i64 = connection.query_row(
            "SELECT COUNT(*) FROM task_tags WHERE task_id = 'task-1'",
            [],
            |row| row.get(0),
        ).expect("link count should be readable");
        let tasks: i64 = connection.query_row(
            "SELECT COUNT(*) FROM tasks WHERE id = 'task-1'",
            [],
            |row| row.get(0),
        ).expect("task count should be readable");
        assert_eq!(remaining, 0, "tag deletion should remove its links");
        assert_eq!(tasks, 1, "tag deletion must not delete the task");
    }

    #[test]
    fn task_cannot_have_duplicate_tag_links() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tags (id, name, color) VALUES ('tag-1', 'Planning', '#9a8bc2')",
            [],
        ).expect("tag should be inserted");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('task-1', 'Example', 1, 1)",
            [],
        ).expect("task should be inserted");
        connection.execute(
            "INSERT INTO task_tags (task_id, tag_id) VALUES ('task-1', 'tag-1')",
            [],
        ).expect("first link should be inserted");
        let duplicate = connection.execute(
            "INSERT INTO task_tags (task_id, tag_id) VALUES ('task-1', 'tag-1')",
            [],
        );
        assert!(duplicate.is_err(), "composite primary key should reject duplicate links");
    }

    #[test]
    fn task_history_migration_backfills_baseline_and_tracks_mutations_after_permanent_delete() {
        let connection = Connection::open_in_memory().expect("database should open");
        connection.execute_batch(include_str!("../migrations/0001_initial.sql")).unwrap();
        connection.execute_batch(include_str!("../migrations/0002_reminder_delivery_state.sql")).unwrap();
        connection.execute_batch(include_str!("../migrations/0003_reminder_snooze.sql")).unwrap();
        connection.execute_batch(include_str!("../migrations/0004_note_categories_tags.sql")).unwrap();
        connection.execute(
            "INSERT INTO tasks (id, title, status, due_at, created_at, updated_at) VALUES ('legacy-history-task', 'Legacy task', 'todo', 500, 10, 10)",
            [],
        ).unwrap();

        migrate(&connection).expect("v4 database should migrate to task history");
        let baseline: (String, String, Option<i64>) = connection.query_row(
            "SELECT event_type, status, due_at FROM task_state_history WHERE task_id = 'legacy-history-task'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(baseline, ("baseline".to_string(), "todo".to_string(), Some(500)));

        connection.execute(
            "UPDATE tasks SET status = 'completed', completed_at = 20, updated_at = 20 WHERE id = 'legacy-history-task'",
            [],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET status = 'todo', completed_at = NULL, due_at = 900, updated_at = 30 WHERE id = 'legacy-history-task'",
            [],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET deleted_at = 40, updated_at = 40 WHERE id = 'legacy-history-task'",
            [],
        ).unwrap();
        connection.execute(
            "UPDATE tasks SET deleted_at = NULL, updated_at = 50 WHERE id = 'legacy-history-task'",
            [],
        ).unwrap();
        connection.execute("DELETE FROM tasks WHERE id = 'legacy-history-task'", []).unwrap();

        let events: Vec<String> = {
            let mut statement = connection.prepare(
                "SELECT event_type FROM task_state_history WHERE task_id = 'legacy-history-task' ORDER BY sequence",
            ).unwrap();
            statement.query_map([], |row| row.get(0)).unwrap()
                .collect::<rusqlite::Result<Vec<String>>>().unwrap()
        };
        assert_eq!(events, vec![
            "baseline", "status_changed", "status_changed", "deleted", "restored", "permanently_deleted"
        ]);
        let retained: i64 = connection.query_row(
            "SELECT COUNT(*) FROM task_state_history WHERE task_id = 'legacy-history-task'",
            [],
            |row| row.get(0),
        ).unwrap();
        assert_eq!(retained, 6, "permanent task deletion must not cascade its analytics history");
    }

    #[test]
    fn new_tasks_are_tracked_automatically_by_database_trigger() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        connection.execute(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('tracked-task', 'Tracked', 100, 100)",
            [],
        ).unwrap();
        let event: (String, String, i64) = connection.query_row(
            "SELECT event_type, status, occurred_at FROM task_state_history WHERE task_id = 'tracked-task'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).unwrap();
        assert_eq!(event, ("created".to_string(), "todo".to_string(), 100));
    }

    #[test]
    fn rejects_invalid_task_status() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        let result = connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('task-1', 'Example', 'unknown', 1, 1)",
            [],
        );
        assert!(result.is_err(), "task status constraint should reject unknown values");
    }
    #[test]
    fn v5_database_migration_adds_monitor_scale_without_losing_window_geometry() {
        let connection = Connection::open_in_memory().expect("database should open");
        for migration in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_reminder_delivery_state.sql"),
            include_str!("../migrations/0003_reminder_snooze.sql"),
            include_str!("../migrations/0004_note_categories_tags.sql"),
            include_str!("../migrations/0005_task_state_history.sql"),
        ] {
            connection.execute_batch(migration).expect("v5 schema should initialize");
        }
        connection.execute(
            "INSERT INTO notes (id, title, created_at, updated_at) VALUES ('note-geometry', 'Keep geometry', 1, 1)",
            [],
        ).unwrap();
        connection.execute(
            "INSERT INTO note_windows (id, note_id, x, y, width, height, monitor_id, updated_at) VALUES ('window-geometry', 'note-geometry', -1200, 80, 360, 300, 'DISPLAY2', 1)",
            [],
        ).unwrap();

        migrate(&connection).expect("v5 database should upgrade to v6");

        let (x, y, monitor_id, scale_factor): (Option<f64>, Option<f64>, Option<String>, f64) =
            connection.query_row(
                "SELECT x, y, monitor_id, scale_factor FROM note_windows WHERE note_id = 'note-geometry'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            ).unwrap();
        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, CURRENT_SCHEMA_VERSION);
        assert_eq!((x, y, monitor_id.as_deref()), (Some(-1200.0), Some(80.0), Some("DISPLAY2")));
        assert_eq!(scale_factor, 1.0, "legacy window positions receive a safe default scale");
    }

    #[test]
    fn v7_migration_adds_reminder_schedule_versions_without_losing_history() {
        let connection = Connection::open_in_memory().expect("database should open");
        for migration in [
            include_str!("../migrations/0001_initial.sql"),
            include_str!("../migrations/0002_reminder_delivery_state.sql"),
            include_str!("../migrations/0003_reminder_snooze.sql"),
            include_str!("../migrations/0004_note_categories_tags.sql"),
            include_str!("../migrations/0005_task_state_history.sql"),
            include_str!("../migrations/0006_note_window_monitor_scale.sql"),
            include_str!("../migrations/0007_app_settings.sql"),
        ] {
            connection.execute_batch(migration).expect("v7 schema should initialize");
        }
        connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('legacy-reminder-task', 'Legacy reminder', 'todo', 1, 1)",
            [],
        ).expect("legacy task should be inserted");
        connection.execute(
            "INSERT INTO reminders (id, task_id, kind, trigger_at, timezone, is_enabled, next_fire_at, created_at, updated_at)
             VALUES ('legacy-reminder', 'legacy-reminder-task', 'due_time', 500, 'local', 1, 500, 1, 1)",
            [],
        ).expect("legacy reminder should be inserted");
        connection.execute(
            "INSERT INTO reminder_executions (id, reminder_id, occurrence_key, scheduled_at, fired_at, delivery_status)
             VALUES ('legacy-execution', 'legacy-reminder', '500', 500, 500, 'delivered')",
            [],
        ).expect("legacy execution should be inserted");

        migrate(&connection).expect("v7 database should migrate to v8");

        let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        let schedule_versions: (i64, i64) = connection.query_row(
            "SELECT r.schedule_version, e.schedule_version
             FROM reminders r JOIN reminder_executions e ON e.reminder_id = r.id
             WHERE r.id = 'legacy-reminder'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(version, 8);
        assert_eq!(schedule_versions, (1, 1));
    }

}
