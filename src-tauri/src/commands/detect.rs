use crate::db::queries::{
    get_task_detail, insert_tasks, list_tasks, list_transcripts, list_violations, reset_task_for_retry,
    TaskRow, TranscriptRow, ViolationRow,
};
use crate::db::DbState;
use crate::core::task_queue::{QueueTask, TaskQueueState};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Clone, serde::Serialize)]
pub struct PickedFileInfo {
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[tauri::command]
pub async fn submit_tasks(
    db_state: State<'_, DbState>,
    queue_state: State<'_, TaskQueueState>,
    file_paths: Vec<String>,
    model: String,
    mode: Option<String>,
) -> Result<Vec<String>, String> {
    if file_paths.is_empty() {
        return Ok(Vec::new());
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

    let task_ids = {
        let conn = db_state
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        insert_tasks(&conn, &file_paths, &model_for_task).map_err(|e| e.to_string())?
    };

    for (task_id, file_path) in task_ids.iter().zip(file_paths.iter()) {
        queue_state.enqueue(QueueTask {
            task_id: task_id.clone(),
        })?;
        let _ = file_path;
    }

    Ok(task_ids)
}

#[tauri::command]
pub async fn get_tasks(
    db_state: State<'_, DbState>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<Vec<TaskRow>, String> {
    let limit = limit.unwrap_or(50);
    let offset = offset.unwrap_or(0);
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    list_tasks(&conn, limit, offset).map_err(|e| e.to_string())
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
pub async fn refresh_word_library(db_state: State<'_, DbState>) -> Result<serde_json::Value, String> {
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
    Ok(to_file_infos(paths))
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
