use rusqlite::Connection;
use std::path::Path;
use std::sync::Mutex;

pub struct DbState(pub Mutex<Connection>, pub std::path::PathBuf);

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(path)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.execute_batch(include_str!("../migrations/0001_initial.sql"))?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;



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
    fn initializes_versioned_schema() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version should be readable");
        assert_eq!(version, 1);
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
    fn rejects_invalid_task_status() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        let result = connection.execute(
            "INSERT INTO tasks (id, title, status, created_at, updated_at) VALUES ('task-1', 'Example', 'unknown', 1, 1)",
            [],
        );
        assert!(result.is_err(), "task status constraint should reject unknown values");
    }
}
