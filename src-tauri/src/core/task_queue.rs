use crate::core::ffmpeg;
use crate::core::model_manager::ensure_model;
use crate::core::model_manager::normalized_model_name;
use crate::core::t2s::to_simplified;
use crate::core::whisper;
use crate::core::word_library;
use crate::core::word_matcher;
use crate::core::{has_nvidia_gpu, resolve_resource_path};
use crate::db::queries::{
    clear_task_outputs, get_task_detail, increment_retry_count, insert_task_log, insert_transcripts,
    insert_task_perf_metric, insert_violations, mark_task_success, update_task_status, upsert_backend_probe_cache,
    upsert_word_library_snapshot, get_backend_probe_cache, list_recoverable_tasks, mark_running_tasks_recovered,
    TaskPerfMetricInput, TranscriptInput, ViolationInput,
};
use crate::db::DbState;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, Semaphore};
use tokio::time::{sleep, Duration};
use tokio_util::sync::CancellationToken;

const MAX_AUTO_RETRY: usize = 3;
const BACKEND_CACHE_TTL_HOURS: i64 = 24;

#[derive(Debug, Clone)]
struct RuntimeOptimizationConfig {
    enable_segment_asr: bool,
    segment_trigger_ms: i64,
    segment_chunk_ms: i64,
    segment_overlap_ms: i64,
    ffmpeg_concurrency: usize,
    whisper_concurrency: usize,
    max_inflight_tasks: usize,
}

impl RuntimeOptimizationConfig {
    fn from_env() -> Self {
        let enable_throughput = env_bool("VD_ENABLE_THROUGHPUT_OPT", true);
        let whisper_default = if enable_throughput { 2 } else { 1 };
        Self {
            enable_segment_asr: env_bool("VD_ENABLE_SEGMENT_ASR", true),
            segment_trigger_ms: env_i64("VD_SEGMENT_TRIGGER_MS", 15 * 60 * 1000),
            segment_chunk_ms: env_i64("VD_SEGMENT_CHUNK_MS", 8 * 60 * 1000),
            segment_overlap_ms: env_i64("VD_SEGMENT_OVERLAP_MS", 0),
            ffmpeg_concurrency: env_usize("VD_FFMPEG_CONCURRENCY", 4),
            whisper_concurrency: env_usize("VD_WHISPER_CONCURRENCY", whisper_default),
            max_inflight_tasks: env_usize("VD_MAX_INFLIGHT_TASKS", 8),
        }
    }
}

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
    let optim = RuntimeOptimizationConfig::from_env();
    let ffmpeg_sem = Arc::new(Semaphore::new(optim.ffmpeg_concurrency.max(1)));
    let whisper_sem = Arc::new(Semaphore::new(optim.whisper_concurrency.max(1)));
    let inflight_sem = Arc::new(Semaphore::new(optim.max_inflight_tasks.max(1)));
    tauri::async_runtime::spawn(async move {
        while let Some(task) = rx.recv().await {
            if queue.take_canceled_before_start(&task.task_id) {
                mark_canceled(&app, &db, &task.task_id, "queued").await;
                continue;
            }
            let worker_permit = match inflight_sem.clone().acquire_owned().await {
                Ok(p) => p,
                Err(_) => break,
            };
            let token = CancellationToken::new();
            queue.register_running(&task.task_id, token.clone());

            let app_cloned = app.clone();
            let db_cloned = db.clone();
            let queue_cloned = queue.clone();
            let ffmpeg_sem_cloned = ffmpeg_sem.clone();
            let whisper_sem_cloned = whisper_sem.clone();
            let optim_cloned = optim.clone();
            let task_id = task.task_id.clone();

            tauri::async_runtime::spawn(async move {
                let _permit = worker_permit;
                process_task(
                    app_cloned.clone(),
                    db_cloned.clone(),
                    task,
                    token,
                    ffmpeg_sem_cloned,
                    whisper_sem_cloned,
                    optim_cloned,
                )
                .await;
                queue_cloned.unregister_running(&task_id);
            });
        }
    });
}

pub fn recover_pending_tasks(db: &DbState, queue: &TaskQueueState) -> Result<usize, String> {
    let tasks = {
        let conn = db
            .conn
            .lock()
            .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
        let _ = mark_running_tasks_recovered(&conn);
        list_recoverable_tasks(&conn).map_err(|e| e.to_string())?
    };

    let recovered_running = tasks.iter().filter(|t| t.status == "running").count();
    for task in &tasks {
        queue.enqueue(QueueTask {
            task_id: task.id.clone(),
        })?;
    }
    if recovered_running > 0 {
        log::warn!(
            "recovered {} running tasks after restart; requeued total {} tasks",
            recovered_running,
            tasks.len()
        );
    }
    Ok(tasks.len())
}

async fn process_task(
    app: AppHandle,
    db: DbState,
    task: QueueTask,
    cancel_token: CancellationToken,
    ffmpeg_sem: Arc<Semaphore>,
    whisper_sem: Arc<Semaphore>,
    optim: RuntimeOptimizationConfig,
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
    let (whisper_path, whisper_runtime) = resolve_whisper_runtime_path();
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
        mark_failed(
            &app,
            &db,
            &task.task_id,
            "WHISPER_NOT_FOUND",
            &format!("whisper runtime not found: {}", whisper_path.display()),
        )
        .await;
        return;
    }
    let queue_wait_ms = compute_queue_wait_ms(&task_detail.created_at);
    let (backend, backend_source, backend_probe_ms) =
        resolve_backend_with_cache(&db, model_name, &whisper_path, &model_path).await;
    let backend_text = backend_to_text(backend);
    if let Ok(conn) = db.conn.lock() {
        let _ = insert_task_log(
            &conn,
            &task.task_id,
            "runtime",
            "info",
            &format!("whisper_runtime={} path={}", whisper_runtime, whisper_path.display()),
        );
    }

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
            &backend_source,
            queue_wait_ms,
            backend_probe_ms,
            cancel_token.clone(),
            ffmpeg_sem.clone(),
            whisper_sem.clone(),
            &optim,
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
    backend_source: &str,
    queue_wait_ms: i64,
    backend_probe_ms: i64,
    cancel_token: CancellationToken,
    ffmpeg_sem: Arc<Semaphore>,
    whisper_sem: Arc<Semaphore>,
    optim: &RuntimeOptimizationConfig,
) -> anyhow::Result<()> {
    let total_start = Instant::now();
    let mut word_lib_load_ms = 0i64;
    let mut match_ms = 0i64;

    let input_path = Path::new(file_path);
    if !input_path.exists() {
        return Err(anyhow::anyhow!(
            "INPUT_NOT_FOUND: file does not exist: {}",
            file_path
        ));
    }

    let temp_dir = local_temp_dir();
    let _ = std::fs::create_dir_all(&temp_dir);

    let duration_ms = ffmpeg::probe_media_duration_ms(ffmpeg_path, input_path)
        .await
        .unwrap_or(0);
    let segment_plan = build_segment_plan(duration_ms, optim);
    let use_segmented_asr = segment_plan.len() > 1;

    {
        let conn = db.conn.lock().map_err(|e| anyhow::anyhow!("DB_WRITE_FAILED: {}", e))?;
        let _ = insert_task_log(
            &conn,
            task_id,
            "optim",
            "info",
            &format!(
                "seg_asr={} segments={} duration_ms={} whisper_concurrency={}",
                use_segmented_asr,
                segment_plan.len(),
                duration_ms,
                optim.whisper_concurrency
            ),
        );
    }

    let mut extract_audio_ms = 0i64;
    let mut asr_ms = 0i64;
    let mut segments = Vec::new();
    let mut asr_backend = backend_from_text(backend);

    if use_segmented_asr {
        set_running_phase(app, db, task_id, "segment_extract_asr", 12, "segment asr start");
        for (seg_idx, (start_ms, duration_ms)) in segment_plan.iter().enumerate() {
            if cancel_token.is_cancelled() {
                anyhow::bail!("TASK_CANCELED");
            }

            let wav_path = temp_dir.join(format!("{}_part_{}.wav", task_id, seg_idx));
            let output_base = temp_dir.join(format!("{}_part_{}_whisper", task_id, seg_idx));

            let extract_start = Instant::now();
            let _permit = ffmpeg_sem.acquire().await?;
            ffmpeg::extract_audio_segment(
                ffmpeg_path,
                input_path,
                &wav_path,
                Some(*start_ms),
                Some(*duration_ms),
                Some(&cancel_token),
            )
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
            extract_audio_ms += extract_start.elapsed().as_millis() as i64;
            drop(_permit);

            let asr_start = Instant::now();
            let _permit = whisper_sem.acquire().await?;
            let transcribe_res = whisper::transcribe(
                whisper_path,
                model_path,
                &wav_path,
                &output_base,
                Some(whisper::Backend::Cuda),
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
            })?;
            asr_ms += asr_start.elapsed().as_millis() as i64;
            asr_backend = transcribe_res.backend;
            drop(_permit);

            let mut part_segments = transcribe_res.segments;
            for seg in &mut part_segments {
                seg.offsets.from += *start_ms;
                seg.offsets.to += *start_ms;
            }
            segments.extend(part_segments);

            let progress = (20.0 + (seg_idx + 1) as f32 / segment_plan.len() as f32 * 45.0) as u8;
            let _ = app.emit(
                "task_progress",
                TaskProgressEvent {
                    task_id: task_id.to_string(),
                    progress: progress.min(70),
                    phase: "segment_asr".into(),
                },
            );

            let _ = std::fs::remove_file(&wav_path);
            let _ = std::fs::remove_file(output_base.with_extension("json"));
        }
    } else {
        let wav_path = temp_dir.join(format!("{}.wav", task_id));
        let output_base = temp_dir.join(format!("{}_whisper", task_id));

        set_running_phase(app, db, task_id, "extract_audio", 10, "extract audio start");
        extract_audio_ms = {
            let stage_start = Instant::now();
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
            stage_start.elapsed().as_millis() as i64
        };

        set_running_phase(app, db, task_id, "asr", 45, "asr start");
        let stage_start = Instant::now();
        let _permit = whisper_sem.acquire().await?;
        let transcribe_res = whisper::transcribe(
            whisper_path,
            model_path,
            &wav_path,
            &output_base,
            Some(whisper::Backend::Cuda),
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
        })?;
        asr_ms = stage_start.elapsed().as_millis() as i64;
        asr_backend = transcribe_res.backend;
        segments = transcribe_res.segments;

        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(output_base.with_extension("json"));
    }

    if matches!(asr_backend, whisper::Backend::Cpu) && has_nvidia_gpu() {
        if let Ok(conn) = db.conn.lock() {
            let _ = insert_task_log(
                &conn,
                task_id,
                "asr",
                "warn",
                "NVIDIA GPU detected but whisper backend fell back to CPU",
            );
        }
    }

    let (hits, word_lib_version, word_lib_snapshot) = if detect_violations {
        set_running_phase(app, db, task_id, "match", 75, "word match start");
        let lib_load_start = Instant::now();
        let word_lib = word_library::load_word_library_cached(false).await?;
        word_lib_load_ms = lib_load_start.elapsed().as_millis() as i64;

        let match_start = Instant::now();
        let hits = word_matcher::match_violations(&segments, &word_lib);
        match_ms = match_start.elapsed().as_millis() as i64;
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
            severity: h.severity,
            context: h.context.clone(),
            start_ms: h.start_ms,
            end_ms: h.end_ms,
            seg_index: h.seg_index as i64,
        })
        .collect::<Vec<_>>();
    let max_violation_severity = hits
        .iter()
        .map(|h| h.severity.unwrap_or(1))
        .max()
        .unwrap_or(0);
    let audio_ms = segments
        .last()
        .map(|seg| seg.offsets.to.max(0))
        .unwrap_or(0);

    {
        let stage_start = Instant::now();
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
        let asr_backend_text = backend_to_text(asr_backend);
        mark_task_success(
            &conn,
            task_id,
            hits.len() as i64,
            max_violation_severity,
            asr_backend_text,
            &word_lib_version,
        )?;
        insert_task_log(
            &conn,
            task_id,
            "done",
            "info",
            &format!(
                "model={} mode={} backend={} succeeded",
                model,
                if detect_violations { "detect" } else { "transcribe" },
                asr_backend_text
            ),
        )?;
        let stage_elapsed = stage_start.elapsed().as_millis() as i64;

        let _ = insert_task_perf_metric(
            &conn,
            &TaskPerfMetricInput {
                task_id: task_id.to_string(),
                model: model.to_string(),
                mode: if detect_violations { "detect".into() } else { "transcribe".into() },
                backend: asr_backend_text.to_string(),
                backend_source: backend_source.to_string(),
                queue_wait_ms,
                backend_probe_ms,
                word_lib_load_ms,
                extract_audio_ms,
                asr_ms,
                match_ms,
                db_write_ms: stage_elapsed,
                total_ms: total_start.elapsed().as_millis() as i64,
                audio_ms,
            },
        );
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

fn resolve_whisper_runtime_path() -> (PathBuf, &'static str) {
    let cuda_path = resolve_resource_path("cuda_dlls/whisper-cli-cuda.exe");
    if has_nvidia_gpu() && cuda_path.exists() {
        return (cuda_path, "cuda-bundle");
    }
    (resolve_resource_path("whisper-cli.exe"), "cpu-default")
}

fn build_segment_plan(duration_ms: i64, optim: &RuntimeOptimizationConfig) -> Vec<(i64, i64)> {
    if !optim.enable_segment_asr
        || duration_ms <= 0
        || duration_ms < optim.segment_trigger_ms.max(1)
        || optim.segment_chunk_ms <= 0
    {
        return vec![(0, duration_ms.max(0))];
    }

    let mut plan = Vec::new();
    let mut start = 0i64;
    let chunk = optim.segment_chunk_ms.max(1);
    let overlap = optim.segment_overlap_ms.max(0).min(chunk / 4);
    while start < duration_ms {
        let remain = duration_ms - start;
        let dur = remain.min(chunk);
        plan.push((start, dur));
        if remain <= chunk {
            break;
        }
        let next_start = start + chunk - overlap;
        if next_start <= start {
            break;
        }
        start = next_start;
    }

    if plan.is_empty() {
        vec![(0, duration_ms.max(0))]
    } else {
        plan
    }
}

fn env_bool(name: &str, default: bool) -> bool {
    match std::env::var(name) {
        Ok(v) => !matches!(v.to_lowercase().as_str(), "0" | "false" | "off" | "no"),
        Err(_) => default,
    }
}

fn env_i64(name: &str, default: i64) -> i64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(default)
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(default)
}

fn compute_queue_wait_ms(created_at: &str) -> i64 {
    DateTime::parse_from_rfc3339(created_at)
        .ok()
        .and_then(|created| {
            let now = Utc::now();
            let created_utc = created.with_timezone(&Utc);
            let diff = now.signed_duration_since(created_utc).num_milliseconds();
            Some(diff.max(0))
        })
        .unwrap_or(0)
}

fn backend_to_text(backend: whisper::Backend) -> &'static str {
    match backend {
        whisper::Backend::Cuda => "cuda",
        whisper::Backend::Vulkan => "vulkan",
        whisper::Backend::Cpu => "cpu",
    }
}

fn backend_from_text(backend: &str) -> whisper::Backend {
    match backend {
        "cuda" => whisper::Backend::Cuda,
        "vulkan" => whisper::Backend::Vulkan,
        _ => whisper::Backend::Cpu,
    }
}

async fn resolve_backend_with_cache(
    db: &DbState,
    model_name: &str,
    whisper_path: &Path,
    model_path: &Path,
) -> (whisper::Backend, String, i64) {
    if has_nvidia_gpu() {
        return (whisper::Backend::Cuda, "nvidia-hint".into(), 0);
    }

    let cache_key = format!(
        "{}|{}|{}",
        model_name,
        whisper_path.display(),
        model_path.display()
    );
    let now = Utc::now().to_rfc3339();
    if let Ok(conn) = db.conn.lock() {
        if let Ok(Some(cache)) = get_backend_probe_cache(&conn, &cache_key, &now) {
            return (backend_from_text(&cache.backend), "cache".into(), cache.probe_ms);
        }
    }

    let probe_start = Instant::now();
    let backend = whisper::detect_backend(whisper_path, model_path).await;
    let probe_ms = probe_start.elapsed().as_millis() as i64;

    let expires_at = (Utc::now() + chrono::Duration::hours(BACKEND_CACHE_TTL_HOURS)).to_rfc3339();
    if let Ok(conn) = db.conn.lock() {
        let _ = upsert_backend_probe_cache(
            &conn,
            &cache_key,
            backend_to_text(backend),
            probe_ms,
            &expires_at,
            None,
            None,
        );
    }

    (backend, "probe".into(), probe_ms)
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
