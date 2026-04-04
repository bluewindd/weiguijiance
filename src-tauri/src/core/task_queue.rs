use crate::core::ffmpeg;
use crate::core::model_manager::ensure_model;
use crate::core::model_manager::normalized_model_name;
use crate::core::t2s::to_simplified;
use crate::core::whisper;
use crate::core::word_library;
use crate::core::word_matcher;
use crate::core::resolve_resource_path;
use crate::db::queries::{
    clear_task_outputs, get_task_detail, increment_retry_count, insert_task_log, insert_transcripts,
    insert_violations, mark_task_success, update_task_status, upsert_word_library_snapshot, TranscriptInput,
    ViolationInput,
};
use crate::db::DbState;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, Semaphore};
use tokio::time::{sleep, Duration};
use tokio_util::sync::CancellationToken;

const MAX_AUTO_RETRY: usize = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueTask {
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStatusEvent {
    pub task_id: String,
    pub status: String,
    pub phase: Option<String>,
    pub error_code: Option<String>,
    pub error_msg: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskProgressEvent {
    pub task_id: String,
    pub progress: u8,
    pub phase: String,
}

#[derive(Clone)]
pub struct TaskQueueState {
    tx: mpsc::UnboundedSender<QueueTask>,
    running_tokens: Arc<Mutex<HashMap<String, CancellationToken>>>,
    canceled_before_start: Arc<Mutex<HashSet<String>>>,
}

impl TaskQueueState {
    pub fn enqueue(&self, task: QueueTask) -> Result<(), String> {
        self.tx
            .send(task)
            .map_err(|e| format!("queue send failed: {}", e))
    }

    pub fn cancel(&self, task_id: &str) -> bool {
        {
            let mut canceled = self
                .canceled_before_start
                .lock()
                .expect("canceled set lock poisoned");
            canceled.insert(task_id.to_string());
        }
        if let Some(token) = self
            .running_tokens
            .lock()
            .expect("running token lock poisoned")
            .get(task_id)
            .cloned()
        {
            token.cancel();
            return true;
        }
        false
    }

    fn take_canceled_before_start(&self, task_id: &str) -> bool {
        self.canceled_before_start
            .lock()
            .expect("canceled set lock poisoned")
            .remove(task_id)
    }

    fn register_running(&self, task_id: &str, token: CancellationToken) {
        self.running_tokens
            .lock()
            .expect("running token lock poisoned")
            .insert(task_id.to_string(), token);
    }

    fn unregister_running(&self, task_id: &str) {
        self.running_tokens
            .lock()
            .expect("running token lock poisoned")
            .remove(task_id);
    }
}

pub fn new_task_queue() -> (TaskQueueState, mpsc::UnboundedReceiver<QueueTask>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (
        TaskQueueState {
            tx,
            running_tokens: Arc::new(Mutex::new(HashMap::new())),
            canceled_before_start: Arc::new(Mutex::new(HashSet::new())),
        },
        rx,
    )
}

pub fn start_worker(app: AppHandle, db: DbState, queue: TaskQueueState, mut rx: mpsc::UnboundedReceiver<QueueTask>) {
    let ffmpeg_sem = Arc::new(Semaphore::new(4));
    let whisper_sem = Arc::new(Semaphore::new(1));
    tauri::async_runtime::spawn(async move {
        while let Some(task) = rx.recv().await {
            if queue.take_canceled_before_start(&task.task_id) {
                mark_canceled(&app, &db, &task.task_id, "queued").await;
                continue;
            }
            let token = CancellationToken::new();
            queue.register_running(&task.task_id, token.clone());

            let app_cloned = app.clone();
            let db_cloned = db.clone();
            let queue_cloned = queue.clone();
            let ffmpeg_sem_cloned = ffmpeg_sem.clone();
            let whisper_sem_cloned = whisper_sem.clone();
            let task_id = task.task_id.clone();

            tauri::async_runtime::spawn(async move {
                process_task(
                    app_cloned.clone(),
                    db_cloned.clone(),
                    task,
                    token,
                    ffmpeg_sem_cloned,
                    whisper_sem_cloned,
                )
                .await;
                queue_cloned.unregister_running(&task_id);
            });
        }
    });
}

async fn process_task(
    app: AppHandle,
    db: DbState,
    task: QueueTask,
    cancel_token: CancellationToken,
    ffmpeg_sem: Arc<Semaphore>,
    whisper_sem: Arc<Semaphore>,
) {
    let task_detail = {
        let conn = match db.conn.lock() {
            Ok(c) => c,
            Err(_) => return,
        };
        match get_task_detail(&conn, &task.task_id) {
            Ok(Some(t)) => t,
            _ => return,
        }
    };

    let ffmpeg_path = resolve_resource_path("ffmpeg.exe");
    let whisper_path = resolve_resource_path("whisper-cli.exe");
    let (model_name, detect_violations) = parse_task_mode(&task_detail.model);
    let model_path = match ensure_model(model_name).await {
        Ok(path) => path,
        Err(e) => {
            mark_failed(&app, &db, &task.task_id, "MODEL_NOT_FOUND", &e.to_string()).await;
            return;
        }
    };

    if !ffmpeg_path.exists() {
        mark_failed(&app, &db, &task.task_id, "FFMPEG_NOT_FOUND", "ffmpeg.exe not found").await;
        return;
    }
    if !whisper_path.exists() {
        mark_failed(&app, &db, &task.task_id, "WHISPER_NOT_FOUND", "whisper-cli.exe not found").await;
        return;
    }
    let backend = whisper::detect_backend(&whisper_path, &model_path).await;
    let backend_text = match backend {
        whisper::Backend::Cuda => "cuda",
        whisper::Backend::Vulkan => "vulkan",
        whisper::Backend::Cpu => "cpu",
    };

    for attempt in 0..=MAX_AUTO_RETRY {
        let run_res = run_single_attempt(
            &app,
            &db,
            &task_detail.id,
            &task_detail.file_path,
            model_name,
            detect_violations,
            &ffmpeg_path,
            &whisper_path,
            &model_path,
            backend_text,
            cancel_token.clone(),
            ffmpeg_sem.clone(),
            whisper_sem.clone(),
        )
        .await;

        match run_res {
            Ok(_) => return,
            Err(err) => {
                let (code, msg) = map_error_code(&err.to_string());
                if code == "TASK_CANCELED" {
                    mark_canceled(&app, &db, &task_detail.id, "running").await;
                    return;
                }
                {
                    let conn = match db.conn.lock() {
                        Ok(c) => c,
                        Err(_) => return,
                    };
                    let _ = insert_task_log(&conn, &task_detail.id, "run", "error", &msg);
                }
                if attempt < MAX_AUTO_RETRY {
                    {
                        let conn = match db.conn.lock() {
                            Ok(c) => c,
                            Err(_) => return,
                        };
                        let _ = increment_retry_count(&conn, &task_detail.id);
                        let _ = update_task_status(&conn, &task_detail.id, "queued", None, None, None, false);
                        let _ = insert_task_log(
                            &conn,
                            &task_detail.id,
                            "retry",
                            "warn",
                            &format!("retrying attempt {}", attempt + 1),
                        );
                    }
                    let _ = app.emit(
                        "task_status",
                        TaskStatusEvent {
                            task_id: task_detail.id.clone(),
                            status: "queued".into(),
                            phase: None,
                            error_code: None,
                            error_msg: None,
                        },
                    );
                    sleep(Duration::from_millis(200)).await;
                    continue;
                }
                mark_failed(&app, &db, &task_detail.id, &code, &msg).await;
                return;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_single_attempt(
    app: &AppHandle,
    db: &DbState,
    task_id: &str,
    file_path: &str,
    model: &str,
    detect_violations: bool,
    ffmpeg_path: &Path,
    whisper_path: &Path,
    model_path: &Path,
    backend: &str,
    cancel_token: CancellationToken,
    ffmpeg_sem: Arc<Semaphore>,
    whisper_sem: Arc<Semaphore>,
) -> anyhow::Result<()> {
    let input_path = Path::new(file_path);
    if !input_path.exists() {
        return Err(anyhow::anyhow!(
            "INPUT_NOT_FOUND: file does not exist: {}",
            file_path
        ));
    }

    let temp_dir = local_temp_dir();
    let _ = std::fs::create_dir_all(&temp_dir);
    let wav_path = temp_dir.join(format!("{}.wav", task_id));
    let output_base = temp_dir.join(format!("{}_whisper", task_id));

    set_running_phase(app, db, task_id, "extract_audio", 10, "extract audio start");
    {
        let _permit = ffmpeg_sem.acquire().await?;
        ffmpeg::extract_audio(ffmpeg_path, input_path, &wav_path, Some(&cancel_token))
            .await
            .map_err(|e| {
                anyhow::anyhow!(
                    "FFMPEG_STAGE_FAILED: ffmpeg={} input={} output={} err={}",
                    ffmpeg_path.display(),
                    input_path.display(),
                    wav_path.display(),
                    e
                )
            })?;
    }

    set_running_phase(app, db, task_id, "asr", 45, "asr start");
    let segments = {
        let _permit = whisper_sem.acquire().await?;
        whisper::transcribe(
            whisper_path,
            model_path,
            &wav_path,
            &output_base,
            Some(&cancel_token),
        )
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "WHISPER_STAGE_FAILED: whisper={} model={} wav={} out={} err={}",
                whisper_path.display(),
                model_path.display(),
                wav_path.display(),
                output_base.display(),
                e
            )
        })?
    };

    let (hits, word_lib_version, word_lib_snapshot) = if detect_violations {
        set_running_phase(app, db, task_id, "match", 75, "word match start");
        let word_lib = word_library::load_word_library().await?;
        let hits = word_matcher::match_violations(&segments, &word_lib.words);
        (
            hits,
            word_lib.version.clone(),
            Some((
                word_lib.version,
                word_lib.source,
                word_lib.words.len() as i64,
                word_lib.sha256,
            )),
        )
    } else {
        set_running_phase(app, db, task_id, "transcribe_only", 75, "transcribe only mode");
        (Vec::new(), "transcribe-only".to_string(), None)
    };

    let transcript_rows = segments
        .iter()
        .enumerate()
        .map(|(idx, seg)| TranscriptInput {
            seg_index: idx as i64,
            start_ms: seg.offsets.from,
            end_ms: seg.offsets.to,
            text: to_simplified(&seg.text),
        })
        .collect::<Vec<_>>();
    let violation_rows = hits
        .iter()
        .map(|h| ViolationInput {
            word: h.word.clone(),
            category: h.category.clone(),
            context: h.context.clone(),
            start_ms: h.start_ms,
            end_ms: h.end_ms,
            seg_index: h.seg_index as i64,
        })
        .collect::<Vec<_>>();

    {
        let mut conn = db
            .conn
            .lock()
            .map_err(|e| anyhow::anyhow!("DB_WRITE_FAILED: {}", e))?;
        clear_task_outputs(&conn, task_id)?;
        insert_transcripts(&mut conn, task_id, &transcript_rows)?;
        insert_violations(&mut conn, task_id, &violation_rows)?;
        if let Some((version, source, word_count, sha256)) = &word_lib_snapshot {
            upsert_word_library_snapshot(
                &conn,
                version,
                source,
                *word_count,
                sha256,
            )?;
        }
        mark_task_success(&conn, task_id, hits.len() as i64, backend, &word_lib_version)?;
        insert_task_log(
            &conn,
            task_id,
            "done",
            "info",
            &format!("model={} mode={} succeeded", model, if detect_violations { "detect" } else { "transcribe" }),
        )?;
    }

    let _ = app.emit(
        "task_progress",
        TaskProgressEvent {
            task_id: task_id.to_string(),
            progress: 100,
            phase: "done".into(),
        },
    );
    let _ = app.emit(
        "task_status",
        TaskStatusEvent {
            task_id: task_id.to_string(),
            status: "succeeded".into(),
            phase: Some("done".into()),
            error_code: None,
            error_msg: None,
        },
    );

    let _ = std::fs::remove_file(&wav_path);
    let _ = std::fs::remove_file(output_base.with_extension("json"));
    Ok(())
}

fn parse_task_mode(raw: &str) -> (&str, bool) {
    let detect = !raw.ends_with(":transcribe");
    (normalized_model_name(raw), detect)
}

fn set_running_phase(app: &AppHandle, db: &DbState, task_id: &str, phase: &str, progress: u8, log: &str) {
    {
        let conn = match db.conn.lock() {
            Ok(c) => c,
            Err(_) => return,
        };
        let _ = update_task_status(&conn, task_id, "running", Some(phase), None, None, false);
        let _ = insert_task_log(&conn, task_id, phase, "info", log);
    }
    let _ = app.emit(
        "task_status",
        TaskStatusEvent {
            task_id: task_id.to_string(),
            status: "running".into(),
            phase: Some(phase.to_string()),
            error_code: None,
            error_msg: None,
        },
    );
    let _ = app.emit(
        "task_progress",
        TaskProgressEvent {
            task_id: task_id.to_string(),
            progress,
            phase: phase.to_string(),
        },
    );
}

async fn mark_failed(app: &AppHandle, db: &DbState, task_id: &str, code: &str, msg: &str) {
    {
        let conn = match db.conn.lock() {
            Ok(c) => c,
            Err(_) => return,
        };
        let _ = update_task_status(&conn, task_id, "failed", None, Some(code), Some(msg), true);
        let _ = insert_task_log(&conn, task_id, "failed", "error", msg);
    }
    let _ = app.emit(
        "task_status",
        TaskStatusEvent {
            task_id: task_id.to_string(),
            status: "failed".into(),
            phase: None,
            error_code: Some(code.to_string()),
            error_msg: Some(msg.to_string()),
        },
    );
}

async fn mark_canceled(app: &AppHandle, db: &DbState, task_id: &str, phase: &str) {
    {
        let conn = match db.conn.lock() {
            Ok(c) => c,
            Err(_) => return,
        };
        let _ = update_task_status(&conn, task_id, "canceled", Some(phase), None, None, true);
        let _ = insert_task_log(&conn, task_id, "canceled", "warn", "task canceled");
    }
    let _ = app.emit(
        "task_status",
        TaskStatusEvent {
            task_id: task_id.to_string(),
            status: "canceled".into(),
            phase: Some(phase.into()),
            error_code: None,
            error_msg: None,
        },
    );
}

fn local_temp_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    base.join("violation-detector").join("temp")
}

fn map_error_code(msg: &str) -> (String, String) {
    if msg.contains("TASK_CANCELED") {
        ("TASK_CANCELED".into(), "task canceled".into())
    } else if msg.contains("FFMPEG_TIMEOUT") {
        ("FFMPEG_TIMEOUT".into(), msg.into())
    } else if msg.contains("FFMPEG_EXTRACT_FAILED") {
        ("FFMPEG_EXTRACT_FAILED".into(), msg.into())
    } else if msg.contains("FFMPEG_OUTPUT_MISSING") {
        ("FFMPEG_OUTPUT_MISSING".into(), msg.into())
    } else if msg.contains("FFMPEG_STAGE_FAILED") {
        ("FFMPEG_STAGE_FAILED".into(), msg.into())
    } else if msg.contains("WHISPER_TIMEOUT") {
        ("WHISPER_TIMEOUT".into(), msg.into())
    } else if msg.contains("WHISPER_ASR_FAILED") {
        ("WHISPER_ASR_FAILED".into(), msg.into())
    } else if msg.contains("WHISPER_OUTPUT_MISSING") {
        ("WHISPER_OUTPUT_MISSING".into(), msg.into())
    } else if msg.contains("WHISPER_OUTPUT_READ_FAILED") {
        ("WHISPER_OUTPUT_READ_FAILED".into(), msg.into())
    } else if msg.contains("WHISPER_STAGE_FAILED") {
        ("WHISPER_STAGE_FAILED".into(), msg.into())
    } else if msg.contains("WHISPER_PARSE_ERROR") {
        ("WHISPER_PARSE_ERROR".into(), msg.into())
    } else if msg.contains("WORD_LIB_INVALID") {
        ("WORD_LIB_INVALID".into(), msg.into())
    } else if msg.contains("WORD_LIB_UNAVAILABLE") {
        ("WORD_LIB_UNAVAILABLE".into(), msg.into())
    } else if msg.contains("MODEL_NOT_FOUND") {
        ("MODEL_NOT_FOUND".into(), msg.into())
    } else if msg.contains("DB_WRITE_FAILED") {
        ("DB_WRITE_FAILED".into(), msg.into())
    } else if msg.contains("INPUT_NOT_FOUND") {
        ("INPUT_NOT_FOUND".into(), msg.into())
    } else {
        ("TASK_EXEC_FAILED".into(), msg.into())
    }
}
