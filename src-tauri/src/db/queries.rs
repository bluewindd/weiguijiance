use anyhow::Result;
use chrono::Utc;
use rusqlite::{params, Connection};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub id: String,
    pub file_name: String,
    pub file_path: String,
    pub status: String,
    pub phase: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
    pub violation_cnt: i64,
    pub retry_count: i64,
    pub created_at: String,
    pub model: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TaskDetail {
    pub id: String,
    pub file_path: String,
    pub model: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViolationRow {
    pub id: i64,
    pub task_id: String,
    pub word: String,
    pub category: Option<String>,
    pub context: String,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptRow {
    pub id: i64,
    pub task_id: String,
    pub seg_index: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct TranscriptInput {
    pub seg_index: i64,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ViolationInput {
    pub word: String,
    pub category: Option<String>,
    pub context: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub seg_index: i64,
}

pub fn insert_tasks(conn: &Connection, file_paths: &[String], model: &str) -> Result<Vec<String>> {
    let now = Utc::now().to_rfc3339();
    let mut ids = Vec::with_capacity(file_paths.len());
    for file_path in file_paths {
        let id = Uuid::new_v4().to_string();
        let file_name = std::path::Path::new(file_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(file_path)
            .to_string();
        conn.execute(
            "INSERT INTO tasks (
                id, file_path, file_name, status, model, violation_cnt, created_at, updated_at, retry_count
             ) VALUES (?1, ?2, ?3, 'queued', ?4, 0, ?5, ?5, 0)",
            params![id, file_path, file_name, model, now],
        )?;
        ids.push(id);
    }
    Ok(ids)
}

pub fn list_tasks(conn: &Connection, limit: u32, offset: u32) -> Result<Vec<TaskRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_name, file_path, status, phase, error_code, error_msg, violation_cnt, retry_count, created_at, model
         FROM tasks
         ORDER BY created_at DESC
         LIMIT ?1 OFFSET ?2",
    )?;
    let rows = stmt
        .query_map(params![limit, offset], |r| {
            Ok(TaskRow {
                id: r.get(0)?,
                file_name: r.get(1)?,
                file_path: r.get(2)?,
                status: r.get(3)?,
                phase: r.get(4)?,
                error_code: r.get(5)?,
                error_msg: r.get(6)?,
                violation_cnt: r.get(7)?,
                retry_count: r.get(8)?,
                created_at: r.get(9)?,
                model: r.get(10)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_task_detail(conn: &Connection, task_id: &str) -> Result<Option<TaskDetail>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_path, COALESCE(model, 'small') as model, status
         FROM tasks WHERE id = ?1 LIMIT 1",
    )?;
    let mut rows = stmt.query(params![task_id])?;
    if let Some(r) = rows.next()? {
        Ok(Some(TaskDetail {
            id: r.get(0)?,
            file_path: r.get(1)?,
            model: r.get(2)?,
            status: r.get(3)?,
        }))
    } else {
        Ok(None)
    }
}

pub fn update_task_status(
    conn: &Connection,
    task_id: &str,
    status: &str,
    phase: Option<&str>,
    error_code: Option<&str>,
    error_msg: Option<&str>,
    finished: bool,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    if finished {
        conn.execute(
            "UPDATE tasks
             SET status = ?1, phase = ?2, error_code = ?3, error_msg = ?4, updated_at = ?5, finished_at = ?5
             WHERE id = ?6",
            params![status, phase, error_code, error_msg, now, task_id],
        )?;
    } else {
        conn.execute(
            "UPDATE tasks
             SET status = ?1, phase = ?2, error_code = ?3, error_msg = ?4, updated_at = ?5
             WHERE id = ?6",
            params![status, phase, error_code, error_msg, now, task_id],
        )?;
    }
    Ok(())
}

pub fn mark_task_success(
    conn: &Connection,
    task_id: &str,
    violation_cnt: i64,
    backend: &str,
    word_lib_ver: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE tasks
         SET status='succeeded', phase='done', violation_cnt=?1, backend=?2, word_lib_ver=?3,
             error_code=NULL, error_msg=NULL, updated_at=?4, finished_at=?4
         WHERE id=?5",
        params![violation_cnt, backend, word_lib_ver, now, task_id],
    )?;
    Ok(())
}

pub fn increment_retry_count(conn: &Connection, task_id: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE tasks SET retry_count = retry_count + 1, updated_at = ?1 WHERE id = ?2",
        params![now, task_id],
    )?;
    Ok(())
}

pub fn clear_task_outputs(conn: &Connection, task_id: &str) -> Result<()> {
    conn.execute("DELETE FROM transcripts WHERE task_id = ?1", params![task_id])?;
    conn.execute("DELETE FROM violations WHERE task_id = ?1", params![task_id])?;
    Ok(())
}

pub fn insert_transcripts(conn: &mut Connection, task_id: &str, rows: &[TranscriptInput]) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO transcripts (task_id, seg_index, start_ms, end_ms, text)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for r in rows {
            stmt.execute(params![task_id, r.seg_index, r.start_ms, r.end_ms, r.text])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn insert_violations(conn: &mut Connection, task_id: &str, rows: &[ViolationInput]) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO violations (task_id, word, category, context, start_ms, end_ms, seg_index)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for r in rows {
            stmt.execute(params![
                task_id, r.word, r.category, r.context, r.start_ms, r.end_ms, r.seg_index
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn insert_task_log(
    conn: &Connection,
    task_id: &str,
    phase: &str,
    level: &str,
    message: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO task_logs (task_id, phase, level, message, timestamp)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![task_id, phase, level, message, now],
    )?;
    Ok(())
}

pub fn list_violations(conn: &Connection, task_id: &str) -> Result<Vec<ViolationRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, word, category, context, start_ms, end_ms
         FROM violations WHERE task_id = ?1 ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map(params![task_id], |r| {
            Ok(ViolationRow {
                id: r.get(0)?,
                task_id: r.get(1)?,
                word: r.get(2)?,
                category: r.get(3)?,
                context: r.get(4)?,
                start_ms: r.get(5)?,
                end_ms: r.get(6)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn list_transcripts(conn: &Connection, task_id: &str) -> Result<Vec<TranscriptRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, seg_index, start_ms, end_ms, text
         FROM transcripts WHERE task_id = ?1 ORDER BY seg_index ASC",
    )?;
    let rows = stmt
        .query_map(params![task_id], |r| {
            Ok(TranscriptRow {
                id: r.get(0)?,
                task_id: r.get(1)?,
                seg_index: r.get(2)?,
                start_ms: r.get(3)?,
                end_ms: r.get(4)?,
                text: r.get(5)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn upsert_word_library_snapshot(
    conn: &Connection,
    version: &str,
    source: &str,
    word_count: i64,
    sha256: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO word_library_snapshots (version, source, word_count, sha256, saved_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(version) DO UPDATE SET
            source=excluded.source,
            word_count=excluded.word_count,
            sha256=excluded.sha256,
            saved_at=excluded.saved_at",
        params![version, source, word_count, sha256, now],
    )?;
    Ok(())
}

pub fn reset_task_for_retry(conn: &Connection, task_id: &str) -> Result<Option<TaskDetail>> {
    let task = get_task_detail(conn, task_id)?;
    let Some(task) = task else { return Ok(None) };
    if task.status != "failed" && task.status != "canceled" {
        return Ok(None);
    }
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE tasks
         SET status='queued', phase=NULL, error_code=NULL, error_msg=NULL, finished_at=NULL, updated_at=?1
         WHERE id=?2",
        params![now, task_id],
    )?;
    Ok(Some(task))
}
