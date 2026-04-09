use anyhow::Result;
use chrono::Utc;
use rusqlite::{params, types::Value, Connection, OptionalExtension};
use serde::Serialize;
use std::fs;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRow {
    pub id: String,
    pub file_name: String,
    pub file_path: String,
    pub file_size: Option<i64>,
    pub file_mtime: Option<String>,
    pub status: String,
    pub phase: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
    pub violation_cnt: i64,
    pub max_violation_severity: i64,
    pub retry_count: i64,
    pub created_at: String,
    pub model: Option<String>,
    pub word_lib_ver: Option<String>,
    pub policy_signature: Option<String>,
    pub archived_at: Option<String>,
    pub archive_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TaskListQuery {
    pub statuses: Vec<String>,
    pub keyword: Option<String>,
    pub severity_min: Option<i64>,
    pub include_archived: bool,
    pub limit: u32,
    pub offset: u32,
}

impl Default for TaskListQuery {
    fn default() -> Self {
        Self {
            statuses: Vec::new(),
            keyword: None,
            severity_min: None,
            include_archived: false,
            limit: 50,
            offset: 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TaskDetail {
    pub id: String,
    pub file_path: String,
    pub file_size: Option<i64>,
    pub file_mtime: Option<String>,
    pub model: String,
    pub word_lib_ver: Option<String>,
    pub policy_signature: Option<String>,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViolationRow {
    pub id: i64,
    pub task_id: String,
    pub word: String,
    pub category: Option<String>,
    pub severity: Option<i64>,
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
    pub severity: Option<i64>,
    pub context: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub seg_index: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPerfMetricRow {
    pub id: i64,
    pub task_id: String,
    pub model: String,
    pub mode: String,
    pub backend: String,
    pub backend_source: String,
    pub queue_wait_ms: i64,
    pub backend_probe_ms: i64,
    pub word_lib_load_ms: i64,
    pub extract_audio_ms: i64,
    pub asr_ms: i64,
    pub match_ms: i64,
    pub db_write_ms: i64,
    pub total_ms: i64,
    pub audio_ms: i64,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct TaskPerfMetricInput {
    pub task_id: String,
    pub model: String,
    pub mode: String,
    pub backend: String,
    pub backend_source: String,
    pub queue_wait_ms: i64,
    pub backend_probe_ms: i64,
    pub word_lib_load_ms: i64,
    pub extract_audio_ms: i64,
    pub asr_ms: i64,
    pub match_ms: i64,
    pub db_write_ms: i64,
    pub total_ms: i64,
    pub audio_ms: i64,
}

#[derive(Debug, Clone)]
pub struct BackendProbeCache {
    pub backend: String,
    pub probe_ms: i64,
}

#[derive(Debug, Clone)]
pub struct RecoverableTask {
    pub id: String,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct SubmitInsertResult {
    pub task_ids: Vec<String>,
    pub queued_ids: Vec<String>,
    pub reused_ids: Vec<String>,
    pub pending_existing_ids: Vec<String>,
}

fn new_local_task_id() -> String {
    format!("manual-{}", Uuid::new_v4())
}

fn read_file_identity(file_path: &str) -> (Option<i64>, Option<String>) {
    let metadata = match fs::metadata(file_path) {
        Ok(v) => v,
        Err(_) => return (None, None),
    };
    let size = Some(metadata.len() as i64);
    let modified = metadata
        .modified()
        .ok()
        .map(|value| chrono::DateTime::<Utc>::from(value).to_rfc3339());
    (size, modified)
}

pub fn insert_or_reuse_tasks(
    conn: &Connection,
    file_paths: &[String],
    model: &str,
    word_lib_ver: &str,
    policy_signature: &str,
    submit_mode: &str,
) -> Result<SubmitInsertResult> {
    let now = Utc::now().to_rfc3339();
    let mode = submit_mode.trim().to_lowercase();
    let force_recheck = mode == "force_recheck";
    let failed_retry = mode == "failed_retry";
    let mut result = SubmitInsertResult {
        task_ids: Vec::with_capacity(file_paths.len()),
        queued_ids: Vec::new(),
        reused_ids: Vec::new(),
        pending_existing_ids: Vec::new(),
    };
    for file_path in file_paths {
        let (file_size, file_mtime) = read_file_identity(file_path);
        if !force_recheck {
            if let Some(existing_id) =
                find_pending_task(conn, file_path, file_size, file_mtime.as_deref(), model, policy_signature)?
            {
                result.task_ids.push(existing_id.clone());
                result.pending_existing_ids.push(existing_id);
                continue;
            }
            if failed_retry {
                if let Some(existing_id) =
                    find_retryable_terminal_task(conn, file_path, file_size, file_mtime.as_deref(), model, policy_signature)?
                {
                    reset_task_for_retry(conn, &existing_id)?;
                    result.task_ids.push(existing_id.clone());
                    result.queued_ids.push(existing_id);
                    continue;
                }
            }
            if let Some(source_id) =
                find_reusable_succeeded_task(conn, file_path, file_size, file_mtime.as_deref(), model, policy_signature)?
            {
                let new_id = clone_task_outputs_as_succeeded(
                    conn,
                    &source_id,
                    file_path,
                    file_size,
                    file_mtime.as_deref(),
                    model,
                    word_lib_ver,
                    policy_signature,
                    &now,
                )?;
                result.task_ids.push(new_id.clone());
                result.reused_ids.push(new_id);
                continue;
            }
        }

        let id = new_local_task_id();
        let file_name = std::path::Path::new(file_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(file_path)
            .to_string();
        conn.execute(
            "INSERT INTO tasks (
                id, file_path, file_name, file_size, file_mtime, status, model, word_lib_ver, policy_signature, violation_cnt, created_at, updated_at, retry_count
             ) VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7, ?8, 0, ?9, ?9, 0)",
            params![id, file_path, file_name, file_size, file_mtime, model, word_lib_ver, policy_signature, now],
        )?;
        result.task_ids.push(id.clone());
        result.queued_ids.push(id);
    }
    Ok(result)
}

fn find_pending_task(
    conn: &Connection,
    file_path: &str,
    file_size: Option<i64>,
    file_mtime: Option<&str>,
    model: &str,
    policy_signature: &str,
) -> Result<Option<String>> {
    let id = conn
        .query_row(
            "SELECT id FROM tasks
             WHERE file_path=?1
               AND COALESCE(file_size, -1)=COALESCE(?2, -1)
               AND COALESCE(file_mtime, '')=COALESCE(?3, '')
               AND model=?4
               AND COALESCE(policy_signature, '')=?5
               AND archived_at IS NULL
               AND status IN ('queued','running')
             ORDER BY created_at DESC
             LIMIT 1",
            params![file_path, file_size, file_mtime, model, policy_signature],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(id)
}

fn find_retryable_terminal_task(
    conn: &Connection,
    file_path: &str,
    file_size: Option<i64>,
    file_mtime: Option<&str>,
    model: &str,
    policy_signature: &str,
) -> Result<Option<String>> {
    let id = conn
        .query_row(
            "SELECT id FROM tasks
             WHERE file_path=?1
               AND COALESCE(file_size, -1)=COALESCE(?2, -1)
               AND COALESCE(file_mtime, '')=COALESCE(?3, '')
               AND model=?4
               AND COALESCE(policy_signature, '')=?5
               AND archived_at IS NULL
               AND status IN ('failed','canceled')
             ORDER BY created_at DESC
             LIMIT 1",
            params![file_path, file_size, file_mtime, model, policy_signature],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(id)
}

fn find_reusable_succeeded_task(
    conn: &Connection,
    file_path: &str,
    file_size: Option<i64>,
    file_mtime: Option<&str>,
    model: &str,
    policy_signature: &str,
) -> Result<Option<String>> {
    let id = conn
        .query_row(
            "SELECT id FROM tasks
             WHERE file_path=?1
               AND COALESCE(file_size, -1)=COALESCE(?2, -1)
               AND COALESCE(file_mtime, '')=COALESCE(?3, '')
               AND model=?4
               AND COALESCE(policy_signature, '')=?5
               AND status='succeeded'
             ORDER BY created_at DESC
             LIMIT 1",
            params![file_path, file_size, file_mtime, model, policy_signature],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(id)
}

fn clone_task_outputs_as_succeeded(
    conn: &Connection,
    source_task_id: &str,
    file_path: &str,
    file_size: Option<i64>,
    file_mtime: Option<&str>,
    model: &str,
    word_lib_ver: &str,
    policy_signature: &str,
    now: &str,
) -> Result<String> {
    let id = new_local_task_id();
    let file_name = std::path::Path::new(file_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file_path)
        .to_string();

    conn.execute(
        "INSERT INTO tasks (
            id, file_path, file_name, file_size, file_mtime, status, phase, backend, model, word_lib_ver, policy_signature,
            violation_cnt, max_violation_severity, created_at, updated_at, finished_at, retry_count
         )
         SELECT
            ?1, ?2, ?3, ?4, ?5, 'succeeded', 'done', backend, ?6, ?7, ?8,
            violation_cnt, COALESCE(max_violation_severity, 0), ?9, ?9, ?9, 0
         FROM tasks
         WHERE id = ?10",
        params![id, file_path, file_name, file_size, file_mtime, model, word_lib_ver, policy_signature, now, source_task_id],
    )?;

    conn.execute(
        "INSERT INTO transcripts (task_id, seg_index, start_ms, end_ms, text)
         SELECT ?1, seg_index, start_ms, end_ms, text
         FROM transcripts
         WHERE task_id = ?2
         ORDER BY seg_index ASC",
        params![id, source_task_id],
    )?;

    conn.execute(
        "INSERT INTO violations (task_id, word, category, severity, context, start_ms, end_ms, seg_index)
         SELECT ?1, word, category, severity, context, start_ms, end_ms, seg_index
         FROM violations
         WHERE task_id = ?2
         ORDER BY id ASC",
        params![id, source_task_id],
    )?;

    conn.execute(
        "INSERT INTO task_logs (task_id, phase, level, message, timestamp)
         VALUES (?1, 'reuse', 'info', ?2, ?3)",
        params![
            id,
            format!("reused results from task {}", source_task_id),
            now
        ],
    )?;

    Ok(id)
}

pub fn list_tasks(conn: &Connection, query: &TaskListQuery) -> Result<Vec<TaskRow>> {
    let mut sql = String::from(
        "SELECT id, file_name, file_path, file_size, file_mtime, status, phase, error_code, error_msg, violation_cnt, COALESCE(max_violation_severity,0), retry_count, created_at, model, word_lib_ver, policy_signature, archived_at, archive_reason
         FROM tasks
         WHERE 1 = 1",
    );
    let mut params = Vec::<Value>::new();
    append_task_filters(&mut sql, &mut params, query);
    sql.push_str(" ORDER BY created_at DESC LIMIT ? OFFSET ?");
    params.push(Value::Integer(query.limit as i64));
    params.push(Value::Integer(query.offset as i64));

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(params), |r| {
            Ok(TaskRow {
                id: r.get(0)?,
                file_name: r.get(1)?,
                file_path: r.get(2)?,
                file_size: r.get(3)?,
                file_mtime: r.get(4)?,
                status: r.get(5)?,
                phase: r.get(6)?,
                error_code: r.get(7)?,
                error_msg: r.get(8)?,
                violation_cnt: r.get(9)?,
                max_violation_severity: r.get(10)?,
                retry_count: r.get(11)?,
                created_at: r.get(12)?,
                model: r.get(13)?,
                word_lib_ver: r.get(14)?,
                policy_signature: r.get(15)?,
                archived_at: r.get(16)?,
                archive_reason: r.get(17)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn count_tasks(conn: &Connection, query: &TaskListQuery) -> Result<i64> {
    let mut sql = String::from("SELECT COUNT(1) FROM tasks WHERE 1 = 1");
    let mut params = Vec::<Value>::new();
    append_task_filters(&mut sql, &mut params, query);
    let count = conn.query_row(&sql, rusqlite::params_from_iter(params), |r| r.get(0))?;
    Ok(count)
}

fn append_task_filters(sql: &mut String, params: &mut Vec<Value>, query: &TaskListQuery) {
    if !query.include_archived {
        sql.push_str(" AND archived_at IS NULL");
    }

    let statuses = sanitize_statuses(&query.statuses);
    if !statuses.is_empty() {
        sql.push_str(" AND status IN (");
        sql.push_str(&std::iter::repeat("?").take(statuses.len()).collect::<Vec<_>>().join(","));
        sql.push(')');
        for status in statuses {
            params.push(Value::Text(status));
        }
    }

    let keyword = query.keyword.as_deref().unwrap_or("").trim();
    if !keyword.is_empty() {
        let like = format!("%{}%", keyword);
        sql.push_str(" AND (file_name LIKE ? OR file_path LIKE ?)");
        params.push(Value::Text(like.clone()));
        params.push(Value::Text(like));
    }

    if let Some(min_severity) = query.severity_min.filter(|v| *v > 0) {
        sql.push_str(" AND COALESCE(max_violation_severity, 0) >= ?");
        params.push(Value::Integer(min_severity));
    }
}

fn sanitize_statuses(statuses: &[String]) -> Vec<String> {
    statuses
        .iter()
        .filter(|s| matches!(s.as_str(), "queued" | "running" | "succeeded" | "failed" | "canceled"))
        .cloned()
        .collect()
}

pub fn get_task_detail(conn: &Connection, task_id: &str) -> Result<Option<TaskDetail>> {
    let mut stmt = conn.prepare(
        "SELECT id, file_path, file_size, file_mtime, COALESCE(model, 'small') as model, word_lib_ver, policy_signature, status, created_at
         FROM tasks WHERE id = ?1 LIMIT 1",
    )?;
    let mut rows = stmt.query(params![task_id])?;
    if let Some(r) = rows.next()? {
        Ok(Some(TaskDetail {
            id: r.get(0)?,
            file_path: r.get(1)?,
            file_size: r.get(2)?,
            file_mtime: r.get(3)?,
            model: r.get(4)?,
            word_lib_ver: r.get(5)?,
            policy_signature: r.get(6)?,
            status: r.get(7)?,
            created_at: r.get(8)?,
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
    max_violation_severity: i64,
    backend: &str,
    word_lib_ver: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE tasks
         SET status='succeeded', phase='done', violation_cnt=?1, max_violation_severity=?2, backend=?3, word_lib_ver=?4,
             error_code=NULL, error_msg=NULL, updated_at=?5, finished_at=?5
         WHERE id=?6",
        params![violation_cnt, max_violation_severity, backend, word_lib_ver, now, task_id],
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
            "INSERT INTO violations (task_id, word, category, severity, context, start_ms, end_ms, seg_index)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for r in rows {
            stmt.execute(params![
                task_id, r.word, r.category, r.severity, r.context, r.start_ms, r.end_ms, r.seg_index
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
        "SELECT id, task_id, word, category, severity, context, start_ms, end_ms
         FROM violations WHERE task_id = ?1 ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map(params![task_id], |r| {
            Ok(ViolationRow {
                id: r.get(0)?,
                task_id: r.get(1)?,
                word: r.get(2)?,
                category: r.get(3)?,
                severity: r.get(4)?,
                context: r.get(5)?,
                start_ms: r.get(6)?,
                end_ms: r.get(7)?,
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

pub fn archive_tasks(conn: &Connection, task_ids: &[String], reason: &str) -> Result<i64> {
    if task_ids.is_empty() {
        return Ok(0);
    }
    let placeholders = std::iter::repeat("?")
        .take(task_ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "UPDATE tasks
         SET archived_at = ?, archive_reason = ?, updated_at = ?
         WHERE archived_at IS NULL
           AND status IN ('succeeded','failed','canceled')
           AND id IN ({})",
        placeholders
    );
    let now = Utc::now().to_rfc3339();
    let mut values: Vec<Value> = Vec::with_capacity(task_ids.len() + 3);
    values.push(Value::Text(now.clone()));
    values.push(Value::Text(reason.to_string()));
    values.push(Value::Text(now));
    for id in task_ids {
        values.push(Value::Text(id.clone()));
    }
    let affected = conn.execute(&sql, rusqlite::params_from_iter(values))?;
    Ok(affected as i64)
}

pub fn restore_all_archived_tasks(conn: &Connection) -> Result<i64> {
    let now = Utc::now().to_rfc3339();
    let affected = conn.execute(
        "UPDATE tasks
         SET archived_at = NULL, archive_reason = NULL, updated_at = ?
         WHERE archived_at IS NOT NULL",
        params![now],
    )?;
    Ok(affected as i64)
}

pub fn archive_all_terminal_tasks(conn: &Connection, reason: &str) -> Result<i64> {
    let now = Utc::now().to_rfc3339();
    let affected = conn.execute(
        "UPDATE tasks
         SET archived_at = ?1, archive_reason = ?2, updated_at = ?1
         WHERE archived_at IS NULL
           AND status IN ('succeeded','failed','canceled')",
        params![now, reason],
    )?;
    Ok(affected as i64)
}

pub fn archive_terminal_tasks_over_limit(conn: &Connection, keep_count: usize) -> Result<i64> {
    let mut stmt = conn.prepare(
        "SELECT id
         FROM tasks
         WHERE status IN ('succeeded','failed','canceled') AND archived_at IS NULL
         ORDER BY created_at DESC
         LIMIT -1 OFFSET ?1",
    )?;
    let ids = stmt
        .query_map(params![keep_count as i64], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    archive_tasks(conn, &ids, "auto-overflow")
}

pub fn get_backend_probe_cache(
    conn: &Connection,
    cache_key: &str,
    now_rfc3339: &str,
) -> Result<Option<BackendProbeCache>> {
    let mut stmt = conn.prepare(
        "SELECT backend, probe_ms
         FROM backend_probe_cache
         WHERE cache_key = ?1 AND expires_at > ?2
         LIMIT 1",
    )?;
    let mut rows = stmt.query(params![cache_key, now_rfc3339])?;
    if let Some(r) = rows.next()? {
        Ok(Some(BackendProbeCache {
            backend: r.get(0)?,
            probe_ms: r.get(1)?,
        }))
    } else {
        Ok(None)
    }
}

pub fn upsert_backend_probe_cache(
    conn: &Connection,
    cache_key: &str,
    backend: &str,
    probe_ms: i64,
    expires_at: &str,
    whisper_version: Option<&str>,
    model_sha256: Option<&str>,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO backend_probe_cache (cache_key, backend, probe_ms, updated_at, expires_at, whisper_version, model_sha256)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(cache_key) DO UPDATE SET
           backend = excluded.backend,
           probe_ms = excluded.probe_ms,
           updated_at = excluded.updated_at,
           expires_at = excluded.expires_at,
           whisper_version = excluded.whisper_version,
           model_sha256 = excluded.model_sha256",
        params![cache_key, backend, probe_ms, now, expires_at, whisper_version, model_sha256],
    )?;
    Ok(())
}

pub fn insert_task_perf_metric(conn: &Connection, input: &TaskPerfMetricInput) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO task_perf_metrics (
            task_id, model, mode, backend, backend_source, queue_wait_ms, backend_probe_ms,
            word_lib_load_ms, extract_audio_ms, asr_ms, match_ms, db_write_ms, total_ms, audio_ms, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            input.task_id,
            input.model,
            input.mode,
            input.backend,
            input.backend_source,
            input.queue_wait_ms,
            input.backend_probe_ms,
            input.word_lib_load_ms,
            input.extract_audio_ms,
            input.asr_ms,
            input.match_ms,
            input.db_write_ms,
            input.total_ms,
            input.audio_ms,
            now
        ],
    )?;
    Ok(())
}

pub fn list_task_perf_metrics(conn: &Connection, limit: u32) -> Result<Vec<TaskPerfMetricRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, task_id, model, mode, backend, backend_source,
                queue_wait_ms, backend_probe_ms, word_lib_load_ms, extract_audio_ms, asr_ms, match_ms, db_write_ms, total_ms, audio_ms, created_at
         FROM task_perf_metrics
         ORDER BY created_at DESC
         LIMIT ?1",
    )?;
    let rows = stmt
        .query_map(params![limit], |r| {
            Ok(TaskPerfMetricRow {
                id: r.get(0)?,
                task_id: r.get(1)?,
                model: r.get(2)?,
                mode: r.get(3)?,
                backend: r.get(4)?,
                backend_source: r.get(5)?,
                queue_wait_ms: r.get(6)?,
                backend_probe_ms: r.get(7)?,
                word_lib_load_ms: r.get(8)?,
                extract_audio_ms: r.get(9)?,
                asr_ms: r.get(10)?,
                match_ms: r.get(11)?,
                db_write_ms: r.get(12)?,
                total_ms: r.get(13)?,
                audio_ms: r.get(14)?,
                created_at: r.get(15)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn mark_running_tasks_recovered(conn: &Connection) -> Result<i64> {
    let now = Utc::now().to_rfc3339();
    let affected = conn.execute(
        "UPDATE tasks
         SET status='queued', phase='recovered_after_restart', updated_at=?1
         WHERE archived_at IS NULL AND status='running'",
        params![now],
    )?;
    Ok(affected as i64)
}

pub fn list_recoverable_tasks(conn: &Connection) -> Result<Vec<RecoverableTask>> {
    let mut stmt = conn.prepare(
        "SELECT id, status
         FROM tasks
         WHERE archived_at IS NULL
           AND status IN ('queued', 'running')
         ORDER BY created_at ASC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(RecoverableTask {
                id: r.get(0)?,
                status: r.get(1)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_app_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    let mut stmt = conn.prepare("SELECT value FROM app_settings WHERE key = ?1 LIMIT 1")?;
    let mut rows = stmt.query(params![key])?;
    if let Some(r) = rows.next()? {
        Ok(Some(r.get(0)?))
    } else {
        Ok(None)
    }
}

pub fn upsert_app_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO app_settings (key, value, updated_at)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET
           value = excluded.value,
           updated_at = excluded.updated_at",
        params![key, value, now],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::{apply_pragmas, create_tables};
    use std::io::Write;

    fn setup_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open memory db");
        apply_pragmas(&conn).expect("apply pragmas");
        create_tables(&conn).expect("create tables");
        conn
    }

    fn create_media_file(name: &str, content: &[u8]) -> String {
        let path = std::env::temp_dir().join(format!("{}-{}.mp4", name, Uuid::new_v4()));
        let mut file = std::fs::File::create(&path).expect("create media file");
        file.write_all(content).expect("write media file");
        path.to_string_lossy().to_string()
    }

    #[test]
    fn insert_or_reuse_tasks_reuses_only_same_policy_signature() {
        let conn = setup_conn();
        let file_path = create_media_file("reuse", b"v1");

        let first = insert_or_reuse_tasks(&conn, std::slice::from_ref(&file_path), "small", "wordlib-v1", "sig-a", "smart_detect")
            .expect("first insert");
        assert_eq!(first.queued_ids.len(), 1);

        conn.execute(
            "UPDATE tasks SET status='succeeded', phase='done', updated_at=?1, finished_at=?1 WHERE id=?2",
            params![Utc::now().to_rfc3339(), first.task_ids[0].clone()],
        )
        .expect("mark success");

        let reused = insert_or_reuse_tasks(&conn, std::slice::from_ref(&file_path), "small", "wordlib-v1", "sig-a", "smart_detect")
            .expect("reuse insert");
        assert_eq!(reused.reused_ids.len(), 1);

        let forced_new = insert_or_reuse_tasks(&conn, std::slice::from_ref(&file_path), "small", "wordlib-v1", "sig-b", "smart_detect")
            .expect("policy miss insert");
        assert_eq!(forced_new.queued_ids.len(), 1);
        assert_eq!(forced_new.reused_ids.len(), 0);
    }

    #[test]
    fn insert_or_reuse_tasks_supports_force_recheck_and_failed_retry() {
        let conn = setup_conn();
        let file_path = create_media_file("retry", b"v2");

        let first = insert_or_reuse_tasks(&conn, std::slice::from_ref(&file_path), "small", "wordlib-v1", "sig-a", "smart_detect")
            .expect("first insert");
        let first_id = first.task_ids[0].clone();
        conn.execute(
            "UPDATE tasks SET status='failed', updated_at=?1 WHERE id=?2",
            params![Utc::now().to_rfc3339(), first_id.clone()],
        )
        .expect("mark failed");

        let failed_retry = insert_or_reuse_tasks(
            &conn,
            std::slice::from_ref(&file_path),
            "small",
            "wordlib-v1",
            "sig-a",
            "failed_retry",
        )
        .expect("failed retry");
        assert_eq!(failed_retry.task_ids, vec![first_id.clone()]);
        assert_eq!(failed_retry.queued_ids, vec![first_id.clone()]);

        let force_recheck = insert_or_reuse_tasks(
            &conn,
            std::slice::from_ref(&file_path),
            "small",
            "wordlib-v1",
            "sig-a",
            "force_recheck",
        )
        .expect("force recheck");
        assert_eq!(force_recheck.queued_ids.len(), 1);
        assert_ne!(force_recheck.queued_ids[0], first_id);
    }
}
