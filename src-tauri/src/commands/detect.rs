use crate::db::queries::{
    archive_all_terminal_tasks, archive_tasks as archive_tasks_rows, archive_terminal_tasks_over_limit, count_tasks,
    get_task_detail, insert_or_reuse_tasks, list_task_perf_metrics, list_tasks, list_transcripts, list_violations,
    reset_task_for_retry, restore_all_archived_tasks, SubmitInsertResult, TaskListQuery, TaskPerfMetricRow, TaskRow,
    TranscriptRow, ViolationRow,
};
use crate::core::task_queue::{QueueTask, TaskQueueState};
use crate::db::DbState;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, serde::Serialize)]
pub struct PickedFileInfo {
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanMediaResult {
    pub files: Vec<PickedFileInfo>,
    pub warnings: Vec<String>,
    pub scanned_roots: usize,
    pub visited_dirs: usize,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskPage {
    pub rows: Vec<TaskRow>,
    pub total: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AffectResult {
    pub affected: i64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmitTasksResult {
    pub task_ids: Vec<String>,
    pub queued_count: usize,
    pub reused_count: usize,
    pub pending_existing_count: usize,
    pub submit_mode: String,
    pub word_lib_version: String,
}

#[tauri::command]
pub async fn submit_tasks(
    db_state: State<'_, DbState>,
    queue_state: State<'_, TaskQueueState>,
    file_paths: Vec<String>,
    model: String,
    mode: Option<String>,
    submit_mode: Option<String>,
) -> Result<SubmitTasksResult, String> {
    if file_paths.is_empty() {
        return Ok(SubmitTasksResult {
            task_ids: Vec::new(),
            queued_count: 0,
            reused_count: 0,
            pending_existing_count: 0,
            submit_mode: "smart_detect".into(),
            word_lib_version: "".into(),
        });
    }
    for p in &file_paths {
        if !is_supported_media(p) {
            return Err(format!("FILE_UNSUPPORTED: {}", p));
        }
    }
    let mode = mode.unwrap_or_else(|| "detect".to_string());
    let model_for_task = if mode == "transcribe" {
        format!("{}:transcribe", model)
    } else {
        model.clone()
    };
    let submit_mode = submit_mode.unwrap_or_else(|| "smart_detect".to_string());
    let word_lib = crate::core::word_library::load_word_library_cached(false)
        .await
        .map_err(|e| e.to_string())?;
    let detection_scope = if mode == "transcribe" { "transcribe" } else { "audio" };
    let policy_signature = crate::core::edge_agent::compute_policy_signature(
        Some(word_lib.version.as_str()),
        Some(model_for_task.as_str()),
        Some(detection_scope),
    );

    let inserted: SubmitInsertResult = {
        let conn = db_state
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        let inserted = insert_or_reuse_tasks(
            &conn,
            &file_paths,
            &model_for_task,
            &word_lib.version,
            &policy_signature,
            &submit_mode,
        )
        .map_err(|e| e.to_string())?;
        let _ = archive_terminal_tasks_over_limit(&conn, 300);
        inserted
    };

    for task_id in &inserted.queued_ids {
        queue_state.enqueue(QueueTask {
            task_id: task_id.clone(),
        })?;
    }

    Ok(SubmitTasksResult {
        task_ids: inserted.task_ids,
        queued_count: inserted.queued_ids.len(),
        reused_count: inserted.reused_ids.len(),
        pending_existing_count: inserted.pending_existing_ids.len(),
        submit_mode,
        word_lib_version: word_lib.version,
    })
}

#[tauri::command]
pub async fn get_tasks(
    db_state: State<'_, DbState>,
    limit: Option<u32>,
    offset: Option<u32>,
    statuses: Option<Vec<String>>,
    keyword: Option<String>,
    severity_min: Option<i64>,
    include_archived: Option<bool>,
) -> Result<TaskPage, String> {
    let query = TaskListQuery {
        statuses: statuses.unwrap_or_default(),
        keyword,
        severity_min,
        include_archived: include_archived.unwrap_or(false),
        limit: limit.unwrap_or(50),
        offset: offset.unwrap_or(0),
    };
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    let rows = list_tasks(&conn, &query).map_err(|e| e.to_string())?;
    let total = count_tasks(&conn, &query).map_err(|e| e.to_string())?;
    Ok(TaskPage { rows, total })
}

fn is_supported_media(path: &str) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    matches!(ext.as_str(), "mp4" | "mov" | "avi" | "mkv" | "mp3" | "wav")
}

#[tauri::command]
pub async fn cancel_task(
    db_state: State<'_, DbState>,
    queue_state: State<'_, TaskQueueState>,
    task_id: String,
) -> Result<(), String> {
    let can_cancel = {
        let conn = db_state
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        match get_task_detail(&conn, &task_id).map_err(|e| e.to_string())? {
            Some(task) => task.status == "queued" || task.status == "running",
            None => false,
        }
    };
    if !can_cancel {
        return Err("task is not cancelable".into());
    }

    let _ = queue_state.cancel(&task_id);
    Ok(())
}

#[tauri::command]
pub async fn retry_task(
    app: AppHandle,
    db_state: State<'_, DbState>,
    queue_state: State<'_, TaskQueueState>,
    task_id: String,
) -> Result<(), String> {
    let task = {
        let conn = db_state
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        reset_task_for_retry(&conn, &task_id).map_err(|e| e.to_string())?
    };
    if task.is_none() {
        return Err("task is not retryable".into());
    }
    queue_state.enqueue(QueueTask {
        task_id: task_id.clone(),
    })?;
    let _ = app.emit(
        "task_status",
        serde_json::json!({
          "taskId": task_id,
          "status": "queued",
          "phase": null
        }),
    );
    Ok(())
}

#[tauri::command]
pub async fn get_violations(
    db_state: State<'_, DbState>,
    task_id: String,
) -> Result<Vec<ViolationRow>, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    list_violations(&conn, &task_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn get_transcripts(
    db_state: State<'_, DbState>,
    task_id: String,
) -> Result<Vec<TranscriptRow>, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    list_transcripts(&conn, &task_id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn archive_tasks(
    db_state: State<'_, DbState>,
    task_ids: Vec<String>,
    reason: Option<String>,
) -> Result<AffectResult, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    let affected =
        archive_tasks_rows(&conn, &task_ids, reason.as_deref().unwrap_or("manual")).map_err(|e| e.to_string())?;
    Ok(AffectResult { affected })
}

#[tauri::command]
pub async fn archive_completed_tasks(
    db_state: State<'_, DbState>,
    reason: Option<String>,
) -> Result<AffectResult, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    let affected =
        archive_all_terminal_tasks(&conn, reason.as_deref().unwrap_or("manual-bulk")).map_err(|e| e.to_string())?;
    Ok(AffectResult { affected })
}

#[tauri::command]
pub async fn restore_archived_tasks(db_state: State<'_, DbState>) -> Result<AffectResult, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    let affected = restore_all_archived_tasks(&conn).map_err(|e| e.to_string())?;
    Ok(AffectResult { affected })
}

#[tauri::command]
pub async fn get_perf_metrics(
    db_state: State<'_, DbState>,
    limit: Option<u32>,
) -> Result<Vec<TaskPerfMetricRow>, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    list_task_perf_metrics(&conn, limit.unwrap_or(20)).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn refresh_word_library(db_state: State<'_, DbState>) -> Result<serde_json::Value, String> {
    crate::core::word_library::invalidate_word_library_cache();
    let lib = crate::core::word_library::load_word_library()
        .await
        .map_err(|e| e.to_string())?;
    {
        let conn = db_state
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        crate::db::queries::upsert_word_library_snapshot(
            &conn,
            &lib.version,
            &lib.source,
            lib.words.len() as i64,
            &lib.sha256,
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(serde_json::json!({
      "version": lib.version,
      "source": lib.source,
      "wordCount": lib.words.len(),
      "sha256": lib.sha256
    }))
}

#[tauri::command]
pub async fn pick_media_files() -> Result<Vec<PickedFileInfo>, String> {
    let files = rfd::FileDialog::new()
        .set_title("选择要检测的音视频文件")
        .add_filter("媒体文件", &["mp4", "mov", "avi", "mkv", "mp3", "wav"])
        .pick_files()
        .unwrap_or_default();

    Ok(to_file_infos(files.into_iter().map(|p| p.to_string_lossy().to_string()).collect()))
}

#[tauri::command]
pub async fn inspect_media_paths(paths: Vec<String>) -> Result<Vec<PickedFileInfo>, String> {
    Ok(scan_media_paths_internal(paths, false).files)
}

#[tauri::command]
pub async fn scan_media_paths(paths: Vec<String>, recursive: Option<bool>) -> Result<ScanMediaResult, String> {
    let recursive = recursive.unwrap_or(true);
    tauri::async_runtime::spawn_blocking(move || scan_media_paths_internal(paths, recursive))
        .await
        .map_err(|e| format!("SCAN_MEDIA_FAILED: {}", e))
}

fn to_file_infos(paths: Vec<String>) -> Vec<PickedFileInfo> {
    let mut out = Vec::new();
    for raw in paths {
        if raw.trim().is_empty() || !is_supported_media(&raw) {
            continue;
        }
        let p = std::path::Path::new(&raw);
        if !p.is_file() {
            continue;
        }
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&raw)
            .to_string();
        out.push(PickedFileInfo {
            path: p.to_string_lossy().to_string(),
            name,
            size,
        });
    }
    out
}

const MAX_SCAN_WARNINGS: usize = 120;

fn scan_media_paths_internal(paths: Vec<String>, recursive: bool) -> ScanMediaResult {
    let mut result = ScanMediaResult {
        files: Vec::new(),
        warnings: Vec::new(),
        scanned_roots: 0,
        visited_dirs: 0,
    };
    let mut seen_files = HashSet::new();
    let mut seen_dirs = HashSet::new();

    for raw in paths {
        let Some(source) = normalize_source_path(&raw) else {
            continue;
        };
        result.scanned_roots += 1;
        let path = PathBuf::from(&source);
        if path.is_file() {
            append_media_file(&path, &mut result.files, &mut seen_files);
            continue;
        }
        if path.is_dir() {
            if recursive {
                scan_dir_recursive(
                    &path,
                    &mut result.files,
                    &mut result.warnings,
                    &mut result.visited_dirs,
                    &mut seen_files,
                    &mut seen_dirs,
                );
            } else {
                scan_dir_one_level(
                    &path,
                    &mut result.files,
                    &mut result.warnings,
                    &mut result.visited_dirs,
                    &mut seen_files,
                );
            }
            continue;
        }
        push_scan_warning(
            &mut result.warnings,
            format!("路径不可访问或不存在：{}", source),
        );
    }

    result
}

fn scan_dir_one_level(
    root: &Path,
    files: &mut Vec<PickedFileInfo>,
    warnings: &mut Vec<String>,
    visited_dirs: &mut usize,
    seen_files: &mut HashSet<String>,
) {
    *visited_dirs += 1;
    let entries = match std::fs::read_dir(root) {
        Ok(v) => v,
        Err(e) => {
            push_scan_warning(
                warnings,
                format!("目录无法访问：{} ({})", root.display(), e),
            );
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(v) => v,
            Err(e) => {
                push_scan_warning(
                    warnings,
                    format!("读取目录项失败：{} ({})", root.display(), e),
                );
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(v) => v,
            Err(e) => {
                push_scan_warning(
                    warnings,
                    format!("读取类型失败：{} ({})", path.display(), e),
                );
                continue;
            }
        };
        if file_type.is_file() {
            append_media_file(&path, files, seen_files);
        }
    }
}

fn normalize_source_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn scan_dir_recursive(
    root: &Path,
    files: &mut Vec<PickedFileInfo>,
    warnings: &mut Vec<String>,
    visited_dirs: &mut usize,
    seen_files: &mut HashSet<String>,
    seen_dirs: &mut HashSet<String>,
) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let dir_key = dir.to_string_lossy().to_lowercase();
        if !seen_dirs.insert(dir_key) {
            continue;
        }
        *visited_dirs += 1;

        let entries = match std::fs::read_dir(&dir) {
            Ok(v) => v,
            Err(e) => {
                push_scan_warning(
                    warnings,
                    format!("目录无法访问：{} ({})", dir.display(), e),
                );
                continue;
            }
        };

        for entry in entries {
            let entry = match entry {
                Ok(v) => v,
                Err(e) => {
                    push_scan_warning(
                        warnings,
                        format!("读取目录项失败：{} ({})", dir.display(), e),
                    );
                    continue;
                }
            };
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(v) => v,
                Err(e) => {
                    push_scan_warning(
                        warnings,
                        format!("读取类型失败：{} ({})", path.display(), e),
                    );
                    continue;
                }
            };
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() {
                append_media_file(&path, files, seen_files);
            }
        }
    }
}

fn append_media_file(path: &Path, files: &mut Vec<PickedFileInfo>, seen_files: &mut HashSet<String>) {
    let raw = path.to_string_lossy().to_string();
    if !is_supported_media(&raw) {
        return;
    }
    let key = raw.to_lowercase();
    if !seen_files.insert(key) {
        return;
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&raw)
        .to_string();
    files.push(PickedFileInfo {
        path: raw,
        name,
        size,
    });
}

fn push_scan_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() < MAX_SCAN_WARNINGS {
        warnings.push(warning);
        return;
    }
    if warnings.len() == MAX_SCAN_WARNINGS {
        warnings.push("警告过多，后续已省略。".to_string());
    }
}
