use anyhow::Result;
use rusqlite::Connection;

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS tasks (
  id            TEXT PRIMARY KEY,
  file_path     TEXT NOT NULL,
  file_name     TEXT NOT NULL,
  file_size     INTEGER,
  file_mtime    TEXT,
  duration_ms   INTEGER,
  status        TEXT NOT NULL DEFAULT 'queued',
  phase         TEXT,
  backend       TEXT,
  model         TEXT,
  word_lib_ver  TEXT,
  policy_signature TEXT,
  violation_cnt INTEGER DEFAULT 0,
  max_violation_severity INTEGER DEFAULT 0,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL,
  finished_at   TEXT,
  error_code    TEXT,
  error_msg     TEXT,
  retry_count   INTEGER DEFAULT 0,
  archived_at   TEXT,
  archive_reason TEXT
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
  severity    INTEGER,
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

CREATE TABLE IF NOT EXISTS backend_probe_cache (
  cache_key        TEXT PRIMARY KEY,
  backend          TEXT NOT NULL,
  probe_ms         INTEGER NOT NULL,
  updated_at       TEXT NOT NULL,
  expires_at       TEXT NOT NULL,
  whisper_version  TEXT,
  model_sha256     TEXT
);

CREATE TABLE IF NOT EXISTS task_perf_metrics (
  id                INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id           TEXT NOT NULL,
  model             TEXT NOT NULL,
  mode              TEXT NOT NULL,
  backend           TEXT NOT NULL,
  backend_source    TEXT NOT NULL,
  queue_wait_ms     INTEGER NOT NULL DEFAULT 0,
  backend_probe_ms  INTEGER NOT NULL DEFAULT 0,
  word_lib_load_ms  INTEGER NOT NULL DEFAULT 0,
  extract_audio_ms  INTEGER NOT NULL DEFAULT 0,
  asr_ms            INTEGER NOT NULL DEFAULT 0,
  match_ms          INTEGER NOT NULL DEFAULT 0,
  db_write_ms       INTEGER NOT NULL DEFAULT 0,
  total_ms          INTEGER NOT NULL DEFAULT 0,
  audio_ms          INTEGER NOT NULL DEFAULT 0,
  created_at        TEXT NOT NULL,
  FOREIGN KEY(task_id) REFERENCES tasks(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS app_settings (
  key        TEXT PRIMARY KEY,
  value      TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tasks_status ON tasks(status);
CREATE INDEX IF NOT EXISTS idx_tasks_created ON tasks(created_at);
CREATE INDEX IF NOT EXISTS idx_tasks_archived_created ON tasks(archived_at, created_at);
CREATE INDEX IF NOT EXISTS idx_violations_task ON violations(task_id);
CREATE INDEX IF NOT EXISTS idx_transcripts_task ON transcripts(task_id);
CREATE INDEX IF NOT EXISTS idx_perf_task_created ON task_perf_metrics(task_id, created_at);
CREATE INDEX IF NOT EXISTS idx_app_settings_updated_at ON app_settings(updated_at);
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
    ensure_table_column(conn, "tasks", "archived_at", "TEXT")?;
    ensure_table_column(conn, "tasks", "archive_reason", "TEXT")?;
    ensure_table_column(conn, "tasks", "max_violation_severity", "INTEGER DEFAULT 0")?;
    ensure_table_column(conn, "tasks", "file_mtime", "TEXT")?;
    ensure_table_column(conn, "tasks", "policy_signature", "TEXT")?;
    ensure_table_column(conn, "violations", "severity", "INTEGER")?;
    Ok(())
}

fn ensure_table_column(
    conn: &Connection,
    table_name: &str,
    column_name: &str,
    column_type: &str,
) -> Result<()> {
    let pragma = format!("PRAGMA table_info({})", table_name);
    let mut stmt = conn.prepare(&pragma)?;
    let columns = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if columns.iter().any(|c| c == column_name) {
        return Ok(());
    }
    let sql = format!(
        "ALTER TABLE {} ADD COLUMN {} {}",
        table_name, column_name, column_type
    );
    conn.execute_batch(&sql)?;
    Ok(())
}
