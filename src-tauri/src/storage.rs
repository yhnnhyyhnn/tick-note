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
    fn initializes_versioned_schema() {
        let connection = open(Path::new(":memory:")).expect("schema should initialize");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("schema version should be readable");
        assert_eq!(version, 1);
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
