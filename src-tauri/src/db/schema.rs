use anyhow::Result;
use rusqlite::Connection;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS tasks (
  id            TEXT PRIMARY KEY,
  file_path     TEXT NOT NULL,
  file_name     TEXT NOT NULL,
  file_size     INTEGER,
  duration_ms   INTEGER,
  status        TEXT NOT NULL DEFAULT 'queued',
  phase         TEXT,
  backend       TEXT,
  model         TEXT,
  word_lib_ver  TEXT,
  violation_cnt INTEGER DEFAULT 0,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  finished_at   TEXT,
  error_code    TEXT,
  error_msg     TEXT,
  retry_count   INTEGER DEFAULT 0
);

CREATE TABLE IF NOT EXISTS transcripts (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id   TEXT NOT NULL,
  seg_index INTEGER NOT NULL,
  start_ms  INTEGER NOT NULL,
  end_ms    INTEGER NOT NULL,
  text      TEXT NOT NULL,
  FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS violations (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id     TEXT NOT NULL,
  word        TEXT NOT NULL,
  category    TEXT,
  context     TEXT NOT NULL,
  start_ms    INTEGER,
  end_ms      INTEGER,
  seg_index   INTEGER,
  FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS task_logs (
  id        INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id   TEXT NOT NULL,
  phase     TEXT NOT NULL,
  level     TEXT NOT NULL,
  message   TEXT NOT NULL,
  timestamp TEXT NOT NULL,
  FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS word_library_snapshots (
  version    TEXT PRIMARY KEY,
  source     TEXT NOT NULL,
  word_count INTEGER NOT NULL,
  sha256     TEXT NOT NULL,
  saved_at   TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
CREATE INDEX IF NOT EXISTS idx_tasks_created ON tasks(created_at);
CREATE INDEX IF NOT EXISTS idx_violations_task ON violations(task_id);
CREATE INDEX IF NOT EXISTS idx_transcripts_task ON transcripts(task_id);
"#;

pub fn apply_pragmas(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
PRAGMA journal_mode=WAL;
PRAGMA foreign_keys=ON;
PRAGMA busy_timeout=5000;
"#,
    )?;
    Ok(())
}

pub fn create_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA_SQL)?;
    Ok(())
}
