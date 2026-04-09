use crate::core::task_queue::{self, QueueTask, TaskQueueState};
use crate::db::DbState;
use anyhow::{Context, Result};
use chrono::{Local, Timelike};
use reqwest::Client;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use sysinfo::System;
use tokio::runtime::Builder;
use tokio::time::sleep;

const CONFIG_ENV_KEY: &str = "VIDEO_GUARD_EDGE_AGENT_CONFIG";
const AUTOSTART_ENV_KEY: &str = "VIDEO_GUARD_AGENT_AUTOSTART";
const DEFAULT_HEARTBEAT_INTERVAL_SEC: u64 = 30;
const DEFAULT_CLAIM_BATCH_SIZE: u32 = 1;
const CPU_LIMIT_PERCENT: f32 = 60.0;
const MEMORY_LIMIT_PERCENT: f32 = 75.0;
const GPU_LIMIT_PERCENT: f32 = 70.0;
const GPU_VRAM_LIMIT_PERCENT: f32 = 75.0;
const LARGE_V3_MIN_VRAM_MB: u64 = 8 * 1024;

#[derive(Debug, Clone)]
pub struct EdgeAgentRuntimePaths {
    pub app_data_dir: PathBuf,
    pub config_path: PathBuf,
    pub state_path: PathBuf,
    pub log_path: PathBuf,
    pub self_check_report_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeScheduleWindow {
    pub start: String,
    pub end: String,
    pub timezone: Option<String>,
    pub enabled: bool,
}

impl Default for EdgeScheduleWindow {
    fn default() -> Self {
        Self {
            start: "19:00".into(),
            end: "09:00".into(),
            timezone: Some("Asia/Shanghai".into()),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeAgentConfig {
    pub enabled: bool,
    pub auto_start: bool,
    pub center_api_base: String,
    pub api_key: Option<String>,
    pub node_id: Option<String>,
    pub editor_name: Option<String>,
    pub machine_name: Option<String>,
    pub preferred_model: String,
    pub heartbeat_interval_sec: u64,
    pub schedule_window: EdgeScheduleWindow,
    pub gpu_name_override: Option<String>,
    pub gpu_vram_mb_override: Option<u64>,
    pub supports_large_v3: Option<bool>,
}

impl Default for EdgeAgentConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_start: false,
            center_api_base: String::new(),
            api_key: None,
            node_id: None,
            editor_name: None,
            machine_name: default_machine_name(),
            preferred_model: "auto".into(),
            heartbeat_interval_sec: DEFAULT_HEARTBEAT_INTERVAL_SEC,
            schedule_window: EdgeScheduleWindow::default(),
            gpu_name_override: None,
            gpu_vram_mb_override: None,
            supports_large_v3: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EdgeResourceSnapshot {
    cpu_percent: Option<f32>,
    memory_percent: Option<f32>,
    gpu_percent: Option<f32>,
    gpu_vram_percent: Option<f32>,
    gpu_vram_used_mb: Option<u64>,
    gpu_vram_total_mb: Option<u64>,
    running_tasks: u32,
    is_busy: bool,
    in_schedule_window: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    local_gate_reasons: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recommended_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_policy_reason: Option<String>,
    collected_at: String,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeRegisterRequest {
    node_id: String,
    editor_name: Option<String>,
    machine_name: Option<String>,
    ip_address: Option<String>,
    software_version: String,
    agent_version: String,
    gpu_name: Option<String>,
    gpu_vram_mb: Option<u64>,
    supports_large_v3: bool,
    preferred_model: String,
    schedule_window: EdgeScheduleWindow,
    resource: EdgeResourceSnapshot,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeHeartbeatRequest {
    node_id: String,
    status: String,
    ip_address: Option<String>,
    running_tasks: u32,
    is_busy: bool,
    in_schedule_window: bool,
    heartbeat_at: String,
    resource: EdgeResourceSnapshot,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeTaskClaimRequest {
    node_id: String,
    limit: u32,
    resource: EdgeResourceSnapshot,
    preferred_model: String,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeTaskStatusRequest {
    node_id: String,
    status: String,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeTaskTranscriptItem {
    seg_index: i64,
    start_ms: i64,
    end_ms: i64,
    text: String,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeTaskResultViolationItem {
    word: String,
    category: Option<String>,
    severity: Option<i64>,
    context: String,
    start_ms: i64,
    end_ms: i64,
    seg_index: i64,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeTaskResultRequest {
    node_id: String,
    filename: String,
    video_path: String,
    normalized_video_path: String,
    file_size: i64,
    file_mtime: String,
    file_hash: Option<String>,
    detect_time: String,
    model_name: Option<String>,
    requested_model: Option<String>,
    wordlist_version: Option<String>,
    trigger_source: Option<String>,
    execution_mode: Option<String>,
    detection_scope: Option<String>,
    policy_signature: Option<String>,
    engine_version: Option<String>,
    rule_pack_version: Option<String>,
    max_severity: i64,
    violations_count: i64,
    transcripts: Vec<EdgeTaskTranscriptItem>,
    violations: Vec<EdgeTaskResultViolationItem>,
    full_text: String,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeManualScanResultItem {
    node_id: String,
    editor_name: Option<String>,
    filename: String,
    video_path: String,
    normalized_video_path: String,
    file_size: i64,
    file_mtime: String,
    file_hash: Option<String>,
    detect_time: String,
    model_name: Option<String>,
    wordlist_version: Option<String>,
    trigger_source: Option<String>,
    execution_mode: Option<String>,
    detection_scope: Option<String>,
    policy_signature: Option<String>,
    engine_version: Option<String>,
    rule_pack_version: Option<String>,
    max_severity: i64,
    violations_count: i64,
    transcripts: Vec<EdgeTaskTranscriptItem>,
    violations: Vec<EdgeTaskResultViolationItem>,
    full_text: String,
    status: String,
}

#[derive(Debug, Clone, Serialize)]
struct EdgeManualScanBatchRequest {
    results: Vec<EdgeManualScanResultItem>,
}

#[derive(Debug, Clone, Deserialize)]
struct EdgeClaimTask {
    id: String,
    video_path: String,
    file_size: Option<i64>,
    file_mtime: Option<String>,
    requested_model: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct EdgeClaimResponse {
    success: bool,
    eligible: Option<bool>,
    reasons: Option<Vec<String>>,
    tasks: Vec<EdgeClaimTask>,
}

#[derive(Debug, Clone)]
struct AgentEnvelope {
    base_url: String,
    register: EdgeRegisterRequest,
    heartbeat: EdgeHeartbeatRequest,
}

#[derive(Clone)]
struct AgentRuntimeContext {
    db: DbState,
    queue: TaskQueueState,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct TrackedEdgeTask {
    task_id: String,
    node_id: String,
    video_path: String,
    normalized_video_path: String,
    file_size: Option<i64>,
    file_mtime: Option<String>,
    requested_model: Option<String>,
    local_model: Option<String>,
    last_reported_status: Option<String>,
    result_uploaded: bool,
}

#[derive(Debug, Clone)]
struct ModelPolicy {
    supports_large_v3: bool,
    preferred_model: String,
    reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct EdgeAgentState {
    tracked_tasks: BTreeMap<String, TrackedEdgeTask>,
}

#[derive(Debug, Clone)]
struct LocalTaskSnapshot {
    status: String,
    error_code: Option<String>,
    error_msg: Option<String>,
}

impl EdgeAgentConfig {
    fn load_or_create() -> Result<(Self, PathBuf)> {
        let config_path = config_path()?;
        if config_path.exists() {
            let config = Self::load_from_path(&config_path)?;
            return Ok((config, config_path));
        }

        let config = Self::default();
        config.save_to_path(&config_path)?;
        Ok((config, config_path))
    }

    fn load_from_path(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("read edge agent config failed: {}", path.display()))?;
        let config = serde_json::from_str::<Self>(&raw)
            .with_context(|| format!("parse edge agent config failed: {}", path.display()))?;
        Ok(config.sanitized())
    }

    fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_string_pretty(&self.clone().sanitized())?;
        fs::write(path, payload)
            .with_context(|| format!("write edge agent config failed: {}", path.display()))?;
        Ok(())
    }

    fn sanitized(mut self) -> Self {
        self.center_api_base = self.center_api_base.trim().trim_end_matches('/').to_string();
        self.api_key = trim_optional(self.api_key);
        self.node_id = trim_optional(self.node_id);
        self.editor_name = trim_optional(self.editor_name);
        self.machine_name = trim_optional(self.machine_name);
        self.gpu_name_override = trim_optional(self.gpu_name_override);
        self.preferred_model = normalize_or_default(&self.preferred_model, "auto");
        self.heartbeat_interval_sec = self.heartbeat_interval_sec.max(5);
        self.schedule_window.start = normalize_or_default(&self.schedule_window.start, "19:00");
        self.schedule_window.end = normalize_or_default(&self.schedule_window.end, "09:00");
        self
    }

    fn effective_node_id(&self) -> String {
        if let Some(node_id) = self.node_id.as_ref().filter(|value| !value.trim().is_empty()) {
            return node_id.trim().to_string();
        }
        let machine = self
            .machine_name
            .clone()
            .or_else(default_machine_name)
            .unwrap_or_else(|| "edge-node".into());
        format!("edge-{}", machine.to_lowercase().replace(' ', "-"))
    }
}

impl EdgeAgentState {
    fn load(path: &Path) -> Self {
        let raw = match fs::read_to_string(path) {
            Ok(value) => value,
            Err(_) => return Self::default(),
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_string_pretty(self)?;
        fs::write(path, payload)?;
        Ok(())
    }
}

pub fn maybe_start_background_agent(db: DbState, queue: TaskQueueState) {
    let (config, path) = match EdgeAgentConfig::load_or_create() {
        Ok(value) => value,
        Err(err) => {
            log::warn!("edge agent config load failed: {}", err);
            return;
        }
    };

    let force_autostart = env::var(AUTOSTART_ENV_KEY)
        .ok()
        .map(|value| is_truthy(&value))
        .unwrap_or(false);
    let should_start = should_start_agent(&config, force_autostart);
    if !should_start {
        return;
    }

    let context = AgentRuntimeContext { db, queue };
    tauri::async_runtime::spawn(async move {
        if let Err(err) = run_loop(path, true, context).await {
            log::warn!("background edge agent stopped: {}", err);
        }
    });
}

pub fn edge_agent_runtime_paths() -> Result<EdgeAgentRuntimePaths> {
    let app_data_dir = crate::db::app_data_dir()?;
    let config_path = config_path()?;
    let state_path = agent_state_path()?;
    let log_path = agent_log_path()?;
    let self_check_report_path = edge_agent_self_check_report_path()?;
    Ok(EdgeAgentRuntimePaths {
        app_data_dir,
        config_path,
        state_path,
        log_path,
        self_check_report_path,
    })
}

pub fn edge_agent_log_path() -> Result<PathBuf> {
    agent_log_path()
}

pub fn run_headless_agent_self_check() -> Result<PathBuf> {
    let paths = edge_agent_runtime_paths()?;
    let config_preexisting = paths.config_path.exists();
    let (config, _) = EdgeAgentConfig::load_or_create()?;
    let (conn, db_path) = crate::db::init_database()?;
    let db = crate::db::DbState::new(conn);
    let resource = collect_resource_snapshot(&config, &db)?;
    let policy = choose_model_policy(&config, &resource);
    let local_gate_reasons = local_claim_block_reasons(&resource);

    let report = json!({
        "generated_at": chrono::Utc::now().to_rfc3339(),
        "paths": {
            "app_data_dir": paths.app_data_dir.display().to_string(),
            "config_path": paths.config_path.display().to_string(),
            "state_path": paths.state_path.display().to_string(),
            "log_path": paths.log_path.display().to_string(),
            "db_path": db_path.display().to_string(),
            "self_check_report_path": paths.self_check_report_path.display().to_string(),
        },
        "config": {
            "preexisting": config_preexisting,
            "enabled": config.enabled,
            "auto_start": config.auto_start,
            "center_api_base": config.center_api_base,
            "api_key_configured": config
                .api_key
                .as_ref()
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false),
            "node_id_effective": config.effective_node_id(),
            "editor_name": config.editor_name,
            "machine_name": config.machine_name,
            "preferred_model": config.preferred_model,
            "heartbeat_interval_sec": config.heartbeat_interval_sec,
            "schedule_window": config.schedule_window,
        },
        "network": {
            "local_ip": local_ip_address(),
        },
        "resource": resource,
        "model_policy": {
            "supports_large_v3": policy.supports_large_v3,
            "preferred_model": policy.preferred_model,
            "reason": policy.reason,
        },
        "local_claim_gate": {
            "eligible": local_gate_reasons.is_empty(),
            "reasons": local_gate_reasons,
        }
    });
    if let Some(parent) = paths.self_check_report_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &paths.self_check_report_path,
        serde_json::to_string_pretty(&report)?,
    )?;
    Ok(paths.self_check_report_path)
}

pub fn run_headless_agent() -> Result<()> {
    let (_, path) = EdgeAgentConfig::load_or_create()?;
    let (conn, db_path) = crate::db::init_database()?;
    let db = crate::db::DbState::new(conn);
    let (queue, queue_rx) = task_queue::new_task_queue();
    task_queue::start_worker(None, db.clone(), queue.clone(), queue_rx);
    let _ = task_queue::recover_pending_tasks(&db, &queue);
    log::info!("headless edge agent database initialized at {}", db_path.display());

    let runtime = Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(run_loop(path, false, AgentRuntimeContext { db, queue }))
}

async fn run_loop(config_path: PathBuf, background_mode: bool, context: AgentRuntimeContext) -> Result<()> {
    let client = Client::builder().timeout(Duration::from_secs(15)).build()?;
    let state_path = agent_state_path()?;
    let mut state = EdgeAgentState::load(&state_path);
    let mut registered = false;

    loop {
        let config = EdgeAgentConfig::load_from_path(&config_path)?;
        if !config.enabled {
            if background_mode {
                log::info!("edge agent disabled; background loop exits");
                return Ok(());
            }
            anyhow::bail!("edge agent is disabled in config");
        }

        if config.center_api_base.trim().is_empty() {
            if background_mode {
                log::warn!("edge agent center_api_base is empty; background loop exits");
                return Ok(());
            }
            anyhow::bail!("center_api_base is required");
        }

        let resource = collect_resource_snapshot(&config, &context.db)?;
        let envelope = build_envelope(&config, resource.clone())?;
        if !registered {
            match post_register(&client, &config, &envelope).await {
                Ok(next_interval) => {
                    registered = true;
                    log::info!("edge node registered: {}", envelope.register.node_id);
                    if next_interval > 0 {
                        state.save(&state_path)?;
                        sleep(Duration::from_secs(next_interval)).await;
                        continue;
                    }
                }
                Err(err) => {
                    log::warn!("edge register failed: {}", err);
                    sleep(Duration::from_secs(config.heartbeat_interval_sec)).await;
                    continue;
                }
            }
        }

        match post_heartbeat(&client, &config, &envelope).await {
            Ok(()) => {
                log::info!("edge heartbeat sent: {}", envelope.heartbeat.node_id);
            }
            Err(err) => {
                if err.to_string().contains("NODE_NOT_REGISTERED") {
                    registered = false;
                }
                log::warn!("edge heartbeat failed: {}", err);
            }
        }

        sync_local_task_statuses(&client, &config, &context.db, &mut state).await;
        let gate_reasons = local_claim_block_reasons(&resource);
        if gate_reasons.is_empty() {
            claim_and_enqueue_tasks(&client, &config, &resource, &context, &mut state).await;
        } else {
            log::info!("edge local claim skipped: {}", gate_reasons.join(","));
        }

        state.save(&state_path)?;
        sleep(Duration::from_secs(config.heartbeat_interval_sec)).await;
    }
}

fn build_envelope(config: &EdgeAgentConfig, resource: EdgeResourceSnapshot) -> Result<AgentEnvelope> {
    let node_id = config.effective_node_id();
    let machine_name = config
        .machine_name
        .clone()
        .or_else(default_machine_name)
        .context("machine name is unavailable")?;
    let ip_address = local_ip_address();
    let policy = choose_model_policy(config, &resource);
    let supports_large_v3 = policy.supports_large_v3;
    let gpu_name = config.gpu_name_override.clone().or_else(|| {
        if supports_large_v3 {
            Some("NVIDIA GPU".into())
        } else {
            None
        }
    });
    let register = EdgeRegisterRequest {
        node_id: node_id.clone(),
        editor_name: config.editor_name.clone(),
        machine_name: Some(machine_name),
        ip_address: ip_address.clone(),
        software_version: env!("CARGO_PKG_VERSION").into(),
        agent_version: env!("CARGO_PKG_VERSION").into(),
        gpu_name,
        gpu_vram_mb: config.gpu_vram_mb_override.or(resource.gpu_vram_total_mb),
        supports_large_v3,
        preferred_model: policy.preferred_model,
        schedule_window: config.schedule_window.clone(),
        resource: resource.clone(),
    };
    let heartbeat = EdgeHeartbeatRequest {
        node_id,
        status: "online".into(),
        ip_address,
        running_tasks: resource.running_tasks,
        is_busy: resource.is_busy,
        in_schedule_window: resource.in_schedule_window,
        heartbeat_at: resource.collected_at.clone(),
        resource,
    };
    Ok(AgentEnvelope {
        base_url: config.center_api_base.trim_end_matches('/').to_string(),
        register,
        heartbeat,
    })
}

fn collect_resource_snapshot(config: &EdgeAgentConfig, db: &DbState) -> Result<EdgeResourceSnapshot> {
    let now = chrono::Utc::now().to_rfc3339();
    let running_tasks = count_active_tasks(db)? as u32;
    let in_schedule_window = is_in_schedule_window(&config.schedule_window, Local::now());
    let (cpu_percent, memory_percent) = collect_cpu_memory_metrics();
    let (gpu_percent, gpu_vram_percent, gpu_vram_used_mb, gpu_vram_total_mb) =
        collect_nvidia_metrics(config.gpu_vram_mb_override);
    let mut resource = EdgeResourceSnapshot {
        cpu_percent,
        memory_percent,
        gpu_percent,
        gpu_vram_percent,
        gpu_vram_used_mb,
        gpu_vram_total_mb,
        running_tasks,
        is_busy: false,
        in_schedule_window,
        local_gate_reasons: Vec::new(),
        recommended_model: None,
        model_policy_reason: None,
        collected_at: now,
    };
    resource.local_gate_reasons = local_claim_block_reasons(&resource);
    resource.is_busy = running_tasks > 0
        || resource
            .local_gate_reasons
            .iter()
            .any(|reason| reason != "outside_schedule_window");
    let policy = choose_model_policy(config, &resource);
    resource.recommended_model = Some(policy.preferred_model);
    resource.model_policy_reason = Some(policy.reason);

    Ok(resource)
}

fn should_claim_more_tasks(resource: &EdgeResourceSnapshot) -> bool {
    local_claim_block_reasons(resource).is_empty()
}

fn local_claim_block_reasons(resource: &EdgeResourceSnapshot) -> Vec<String> {
    let mut reasons = Vec::new();
    if !resource.in_schedule_window {
        reasons.push("outside_schedule_window".to_string());
    }
    if resource.running_tasks > 0 {
        reasons.push("running_tasks_present".to_string());
    }
    if exceeds_limit(resource.cpu_percent, CPU_LIMIT_PERCENT) {
        reasons.push("cpu_percent_threshold".to_string());
    }
    if exceeds_limit(resource.memory_percent, MEMORY_LIMIT_PERCENT) {
        reasons.push("memory_percent_threshold".to_string());
    }
    if exceeds_limit(resource.gpu_percent, GPU_LIMIT_PERCENT) {
        reasons.push("gpu_percent_threshold".to_string());
    }
    if exceeds_limit(resource.gpu_vram_percent, GPU_VRAM_LIMIT_PERCENT) {
        reasons.push("gpu_vram_percent_threshold".to_string());
    }
    reasons
}

async fn claim_and_enqueue_tasks(
    client: &Client,
    config: &EdgeAgentConfig,
    resource: &EdgeResourceSnapshot,
    context: &AgentRuntimeContext,
    state: &mut EdgeAgentState,
) {
    let response = match post_claim(client, config, resource).await {
        Ok(value) => value,
        Err(err) => {
            log::warn!("edge task claim failed: {}", err);
            return;
        }
    };
    if !response.success {
        log::warn!("edge claim response marked as unsuccessful");
        return;
    }
    if response.eligible == Some(false) {
        let reasons = response.reasons.unwrap_or_default().join(",");
        log::info!("edge claim skipped by center gate: {}", reasons);
        return;
    }

    let policy = choose_model_policy(config, resource);
    for task in response.tasks {
        let local_model = choose_local_task_model(&task, &policy);
        match ensure_local_claimed_task(&context.db, &task, &local_model) {
            Ok(inserted) => {
                if inserted {
                    if let Err(err) = context.queue.enqueue(QueueTask {
                        task_id: task.id.clone(),
                    }) {
                        log::warn!("enqueue claimed task failed: {} {}", task.id, err);
                        continue;
                    }
                }
                state.tracked_tasks.insert(
                    task.id.clone(),
                    TrackedEdgeTask {
                        task_id: task.id.clone(),
                        node_id: config.effective_node_id(),
                        video_path: task.video_path.clone(),
                        normalized_video_path: normalize_path(&task.video_path),
                        file_size: task.file_size,
                        file_mtime: task.file_mtime.clone(),
                        requested_model: task.requested_model.clone(),
                        local_model: Some(local_model.clone()),
                        last_reported_status: None,
                        result_uploaded: false,
                    },
                );
                log::info!(
                    "claimed remote task: {} requested_model={:?} local_model={}",
                    task.id,
                    task.requested_model,
                    local_model
                );
            }
            Err(err) => {
                log::warn!("persist claimed task failed: {} {}", task.id, err);
            }
        }
    }
}

async fn sync_local_task_statuses(
    client: &Client,
    config: &EdgeAgentConfig,
    db: &DbState,
    state: &mut EdgeAgentState,
) {
    let task_ids = state.tracked_tasks.keys().cloned().collect::<Vec<_>>();
    let mut completed = Vec::new();

    for task_id in task_ids {
        let Some(tracked) = state.tracked_tasks.get_mut(&task_id) else {
            continue;
        };
        let snapshot = match load_local_task_snapshot(db, &task_id) {
            Ok(Some(value)) => value,
            Ok(None) => continue,
            Err(err) => {
                log::warn!("load local task snapshot failed: {} {}", task_id, err);
                continue;
            }
        };

        let Some(center_status) = map_local_status_to_center_status(&snapshot.status) else {
            continue;
        };
        if tracked.last_reported_status.as_deref() == Some(center_status) {
            if matches!(center_status, "failed" | "cancelled")
                || (center_status == "completed" && tracked.result_uploaded)
            {
                completed.push(task_id.clone());
                continue;
            }
        }

        if center_status == "completed" && !tracked.result_uploaded {
            match build_result_payload(db, tracked) {
                Ok(payload) => match post_task_result(client, config, &task_id, &payload).await {
                    Ok(()) => {
                        tracked.result_uploaded = true;
                        tracked.last_reported_status = Some(center_status.to_string());
                        completed.push(task_id.clone());
                    }
                    Err(err) => {
                        log::warn!("edge task result upload failed: {} {}", task_id, err);
                    }
                },
                Err(err) => {
                    log::warn!("build task result payload failed: {} {}", task_id, err);
                }
            }
            continue;
        }

        let last_error = format_status_error(&snapshot);
        match post_task_status(client, config, &task_id, center_status, last_error).await {
            Ok(()) => {
                tracked.last_reported_status = Some(center_status.to_string());
                if matches!(center_status, "failed" | "cancelled") {
                    completed.push(task_id.clone());
                }
            }
            Err(err) => {
                log::warn!("edge task status sync failed: {} {}", task_id, err);
            }
        }
    }

    for task_id in completed {
        state.tracked_tasks.remove(&task_id);
    }
}

fn map_local_status_to_center_status(status: &str) -> Option<&'static str> {
    match status {
        "running" => Some("running"),
        "failed" => Some("failed"),
        "canceled" => Some("cancelled"),
        "succeeded" => Some("completed"),
        _ => None,
    }
}

fn format_status_error(snapshot: &LocalTaskSnapshot) -> Option<String> {
    match (snapshot.error_code.as_deref(), snapshot.error_msg.as_deref()) {
        (Some(code), Some(message)) if !code.is_empty() && !message.is_empty() => Some(format!("{}: {}", code, message)),
        (Some(code), _) if !code.is_empty() => Some(code.to_string()),
        (_, Some(message)) if !message.is_empty() => Some(message.to_string()),
        _ => None,
    }
}

fn choose_model_policy(config: &EdgeAgentConfig, resource: &EdgeResourceSnapshot) -> ModelPolicy {
    let gpu_name = config
        .gpu_name_override
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let vram_mb = config.gpu_vram_mb_override.or(resource.gpu_vram_total_mb);
    let nvidia_available = crate::core::has_nvidia_gpu() || config.gpu_vram_mb_override.is_some();
    let capable_vram = vram_mb.map(|value| value >= LARGE_V3_MIN_VRAM_MB).unwrap_or(false);
    let is_1060_6g = gpu_name.contains("1060") || vram_mb.map(|value| value <= 6 * 1024).unwrap_or(false);
    let auto_supports_large_v3 = nvidia_available && capable_vram && !is_1060_6g;
    let supports_large_v3 = config.supports_large_v3.unwrap_or(auto_supports_large_v3);
    let configured = config.preferred_model.trim();

    if supports_large_v3 && is_large_v3_model(configured) {
        return ModelPolicy {
            supports_large_v3,
            preferred_model: normalize_large_v3_model(configured).to_string(),
            reason: format!("configured_large_v3_allowed_vram_mb={}", vram_mb.unwrap_or(0)),
        };
    }
    if supports_large_v3 && configured.is_empty() {
        return ModelPolicy {
            supports_large_v3,
            preferred_model: "large-v3-turbo".into(),
            reason: format!("auto_large_v3_allowed_vram_mb={}", vram_mb.unwrap_or(0)),
        };
    }
    if supports_large_v3 && matches!(configured, "auto" | "large-v3") {
        return ModelPolicy {
            supports_large_v3,
            preferred_model: "large-v3-turbo".into(),
            reason: format!("auto_large_v3_allowed_vram_mb={}", vram_mb.unwrap_or(0)),
        };
    }

    let fallback = if configured.eq_ignore_ascii_case("medium") {
        "medium"
    } else if configured.eq_ignore_ascii_case("small") || configured.is_empty() || configured.eq_ignore_ascii_case("auto") {
        "small"
    } else if is_large_v3_model(configured) {
        "medium"
    } else {
        configured
    };
    let reason = if is_1060_6g {
        format!("large_v3_blocked_1060_or_6g_vram_mb={}", vram_mb.unwrap_or(0))
    } else if !capable_vram {
        format!("large_v3_blocked_vram_lt_{}mb_actual={}", LARGE_V3_MIN_VRAM_MB, vram_mb.unwrap_or(0))
    } else {
        "configured_non_large_v3".into()
    };

    ModelPolicy {
        supports_large_v3,
        preferred_model: fallback.to_string(),
        reason,
    }
}

fn choose_local_task_model(task: &EdgeClaimTask, policy: &ModelPolicy) -> String {
    let requested = task.requested_model.as_deref().unwrap_or("").trim();
    if requested.is_empty() {
        return policy.preferred_model.clone();
    }
    if is_large_v3_model(requested) {
        if policy.supports_large_v3 {
            return normalize_large_v3_model(requested).to_string();
        }
        return "medium".into();
    }
    requested.to_string()
}

fn is_large_v3_model(model: &str) -> bool {
    matches!(model.trim(), "large-v3" | "large-v3-turbo")
}

fn normalize_large_v3_model(model: &str) -> &str {
    if model.trim() == "large-v3" {
        "large-v3-turbo"
    } else {
        model.trim()
    }
}

fn ensure_local_claimed_task(db: &DbState, task: &EdgeClaimTask, default_model: &str) -> Result<bool> {
    let now = chrono::Utc::now().to_rfc3339();
    let file_name = Path::new(&task.video_path)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(task.video_path.as_str())
        .to_string();
    let model = default_model.to_string();

    let conn = db
        .conn
        .lock()
        .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
    let existing = conn
        .query_row(
            "SELECT status FROM tasks WHERE id = ?1 LIMIT 1",
            params![task.id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if existing.is_some() {
        return Ok(false);
    }

    conn.execute(
        "INSERT INTO tasks (
            id, file_path, file_name, file_size, status, model, violation_cnt, created_at, updated_at, retry_count
         ) VALUES (?1, ?2, ?3, ?4, 'queued', ?5, 0, ?6, ?6, 0)",
        params![task.id, task.video_path, file_name, task.file_size, model, now],
    )?;
    Ok(true)
}

fn load_local_task_snapshot(db: &DbState, task_id: &str) -> Result<Option<LocalTaskSnapshot>> {
    let conn = db
        .conn
        .lock()
        .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
    let row = conn
        .query_row(
            "SELECT status, error_code, error_msg FROM tasks WHERE id = ?1 LIMIT 1",
            params![task_id],
            |r| {
                Ok(LocalTaskSnapshot {
                    status: r.get(0)?,
                    error_code: r.get(1)?,
                    error_msg: r.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

fn count_active_tasks(db: &DbState) -> Result<i64> {
    let conn = db
        .conn
        .lock()
        .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
    let count = conn.query_row(
        "SELECT COUNT(1) FROM tasks WHERE archived_at IS NULL AND status IN ('queued', 'running')",
        [],
        |row| row.get(0),
    )?;
    Ok(count)
}

async fn post_register(client: &Client, config: &EdgeAgentConfig, envelope: &AgentEnvelope) -> Result<u64> {
    let response = client
        .post(format!("{}/api/edge/register", envelope.base_url))
        .headers(build_headers(config)?)
        .json(&envelope.register)
        .send()
        .await?;
    parse_success_response(response).await
}

async fn post_heartbeat(client: &Client, config: &EdgeAgentConfig, envelope: &AgentEnvelope) -> Result<()> {
    let response = client
        .post(format!("{}/api/edge/heartbeat", envelope.base_url))
        .headers(build_headers(config)?)
        .json(&envelope.heartbeat)
        .send()
        .await?;
    let _ = parse_success_response(response).await?;
    Ok(())
}

async fn post_claim(client: &Client, config: &EdgeAgentConfig, resource: &EdgeResourceSnapshot) -> Result<EdgeClaimResponse> {
    let payload = EdgeTaskClaimRequest {
        node_id: config.effective_node_id(),
        limit: DEFAULT_CLAIM_BATCH_SIZE,
        resource: resource.clone(),
        preferred_model: resource
            .recommended_model
            .clone()
            .unwrap_or_else(|| config.preferred_model.clone()),
    };
    let response = client
        .post(format!("{}/api/edge/tasks/claim", config.center_api_base))
        .headers(build_headers(config)?)
        .json(&payload)
        .send()
        .await?;
    parse_json_response::<EdgeClaimResponse>(response).await
}

async fn post_task_status(
    client: &Client,
    config: &EdgeAgentConfig,
    task_id: &str,
    status: &str,
    last_error: Option<String>,
) -> Result<()> {
    let payload = EdgeTaskStatusRequest {
        node_id: config.effective_node_id(),
        status: status.to_string(),
        last_error,
    };
    let response = client
        .post(format!("{}/api/edge/tasks/{}/status", config.center_api_base, task_id))
        .headers(build_headers(config)?)
        .json(&payload)
        .send()
        .await?;
    let _ = parse_success_response(response).await?;
    Ok(())
}

async fn post_task_result(
    client: &Client,
    config: &EdgeAgentConfig,
    task_id: &str,
    payload: &EdgeTaskResultRequest,
) -> Result<()> {
    let response = client
        .post(format!("{}/api/edge/tasks/{}/result", config.center_api_base, task_id))
        .headers(build_headers(config)?)
        .json(payload)
        .send()
        .await?;
    let _ = parse_success_response(response).await?;
    Ok(())
}

async fn post_manual_scan_batch(
    client: &Client,
    config: &EdgeAgentConfig,
    payload: &EdgeManualScanBatchRequest,
) -> Result<()> {
    let response = client
        .post(format!("{}/api/edge/results/batch", config.center_api_base))
        .headers(build_headers(config)?)
        .json(payload)
        .send()
        .await?;
    let _ = parse_success_response(response).await?;
    Ok(())
}

fn build_headers(config: &EdgeAgentConfig) -> Result<reqwest::header::HeaderMap> {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(api_key) = config.api_key.as_ref().filter(|value| !value.trim().is_empty()) {
        headers.insert(
            "X-API-Key",
            reqwest::header::HeaderValue::from_str(api_key.trim())
                .context("invalid X-API-Key header value")?,
        );
    }
    Ok(headers)
}

async fn parse_success_response(response: reqwest::Response) -> Result<u64> {
    let payload = parse_json_response::<Value>(response).await?;
    if payload.get("success").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(
            payload
                .get("next_heartbeat_in_sec")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        );
    }
    anyhow::bail!("unexpected edge response: {}", payload)
}

async fn parse_json_response<T>(response: reqwest::Response) -> Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("HTTP {}: {}", status, body);
    }
    serde_json::from_str::<T>(&body).with_context(|| format!("parse response json failed: {}", body))
}

fn config_path() -> Result<PathBuf> {
    if let Ok(value) = env::var(CONFIG_ENV_KEY) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    Ok(crate::db::app_data_dir()?.join("edge_agent.json"))
}

fn agent_state_path() -> Result<PathBuf> {
    Ok(crate::db::app_data_dir()?.join("edge_agent_state.json"))
}

fn agent_log_path() -> Result<PathBuf> {
    Ok(crate::db::app_data_dir()?.join("logs").join("edge-agent.log"))
}

fn edge_agent_self_check_report_path() -> Result<PathBuf> {
    Ok(crate::db::app_data_dir()?.join("edge-agent-self-check.json"))
}

fn collect_cpu_memory_metrics() -> (Option<f32>, Option<f32>) {
    let mut system = System::new_all();
    system.refresh_all();
    let cpu_percent = Some(system.global_cpu_info().cpu_usage());
    let total_memory = system.total_memory();
    let used_memory = system.used_memory();
    let memory_percent = if total_memory > 0 {
        Some((used_memory as f32 / total_memory as f32) * 100.0)
    } else {
        None
    };
    (cpu_percent, memory_percent)
}

fn collect_nvidia_metrics(total_override: Option<u64>) -> (Option<f32>, Option<f32>, Option<u64>, Option<u64>) {
    let output = Command::new("nvidia-smi")
        .args([
            "--query-gpu=utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output();
    let Ok(output) = output else {
        return (None, None, None, total_override);
    };
    if !output.status.success() {
        return (None, None, None, total_override);
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(first_line) = stdout.lines().next() else {
        return (None, None, None, total_override);
    };
    let parts = first_line.split(',').map(|part| part.trim()).collect::<Vec<_>>();
    if parts.len() < 3 {
        return (None, None, None, total_override);
    }

    let gpu_percent = parts[0].parse::<f32>().ok();
    let gpu_vram_used_mb = parts[1].parse::<u64>().ok();
    let gpu_vram_total_mb = parts[2].parse::<u64>().ok().or(total_override);
    let gpu_vram_percent = match (gpu_vram_used_mb, gpu_vram_total_mb) {
        (Some(used), Some(total)) if total > 0 => Some((used as f32 / total as f32) * 100.0),
        _ => None,
    };
    (gpu_percent, gpu_vram_percent, gpu_vram_used_mb, gpu_vram_total_mb)
}

fn exceeds_limit(value: Option<f32>, limit: f32) -> bool {
    value.map(|current| current >= limit).unwrap_or(false)
}

fn build_result_payload(db: &DbState, tracked: &TrackedEdgeTask) -> Result<EdgeTaskResultRequest> {
    let transcripts = load_transcripts(db, &tracked.task_id)?;
    let violations = load_violations(db, &tracked.task_id)?;
    let full_text = transcripts
        .iter()
        .map(|item| item.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    let max_severity = violations
        .iter()
        .filter_map(|item| item.severity)
        .max()
        .unwrap_or(0);
    let (file_size, file_mtime) = resolve_file_identity(tracked)?;
    let filename = Path::new(&tracked.video_path)
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(tracked.video_path.as_str())
        .to_string();
    let model_name = tracked.local_model.clone().or_else(|| tracked.requested_model.clone());
    let wordlist_version = load_wordlist_version(db, &tracked.task_id)?;
    let detection_scope = Some("audio".to_string());
    let policy_signature = Some(compute_policy_signature(
        wordlist_version.as_deref(),
        model_name.as_deref(),
        detection_scope.as_deref(),
    ));

    Ok(EdgeTaskResultRequest {
        node_id: tracked.node_id.clone(),
        filename,
        video_path: tracked.video_path.clone(),
        normalized_video_path: tracked.normalized_video_path.clone(),
        file_size,
        file_mtime,
        file_hash: None,
        detect_time: chrono::Utc::now().to_rfc3339(),
        model_name,
        requested_model: tracked.requested_model.clone(),
        wordlist_version,
        trigger_source: Some("edge_auto".to_string()),
        execution_mode: Some("edge_distributed".to_string()),
        detection_scope,
        policy_signature,
        engine_version: None,
        rule_pack_version: None,
        max_severity,
        violations_count: violations.len() as i64,
        transcripts,
        violations,
        full_text,
    })
}

pub async fn report_manual_task_result(db: &DbState, task_id: &str, model_name: &str) -> Result<()> {
    let (config, _) = EdgeAgentConfig::load_or_create()?;
    if config.center_api_base.trim().is_empty() {
        return Ok(());
    }

    let task_row = {
        let conn = db
            .conn
            .lock()
            .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
        conn
            .query_row(
                "SELECT file_path, file_name, file_size, file_mtime, word_lib_ver, COALESCE(max_violation_severity, 0)
                 FROM tasks WHERE id = ?1 LIMIT 1",
                params![task_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                        row.get::<_, i64>(5)?,
                    ))
                },
            )
            .optional()?
    };

    let Some((video_path, filename, file_size_opt, file_mtime_opt, wordlist_version, max_severity)) = task_row else {
        return Ok(());
    };

    let tracked = TrackedEdgeTask {
        task_id: task_id.to_string(),
        node_id: config.effective_node_id(),
        video_path: video_path.clone(),
        normalized_video_path: normalize_video_path(&video_path),
        file_size: file_size_opt,
        file_mtime: file_mtime_opt,
        requested_model: Some(model_name.to_string()),
        local_model: Some(model_name.to_string()),
        last_reported_status: Some("succeeded".to_string()),
        result_uploaded: false,
    };
    let transcripts = load_transcripts(db, task_id)?;
    let violations = load_violations(db, task_id)?;
    let full_text = transcripts.iter().map(|item| item.text.clone()).collect::<Vec<_>>().join("\n");
    let (file_size, file_mtime) = resolve_file_identity(&tracked)?;
    let detection_scope = Some("audio".to_string());
    let payload = EdgeManualScanBatchRequest {
        results: vec![EdgeManualScanResultItem {
            node_id: config.effective_node_id(),
            editor_name: config.editor_name.clone(),
            filename,
            video_path: video_path.clone(),
            normalized_video_path: normalize_video_path(&video_path),
            file_size,
            file_mtime,
            file_hash: None,
            detect_time: chrono::Utc::now().to_rfc3339(),
            model_name: Some(model_name.to_string()),
            wordlist_version: wordlist_version.clone(),
            trigger_source: Some("edge_manual".to_string()),
            execution_mode: Some("hybrid".to_string()),
            detection_scope: detection_scope.clone(),
            policy_signature: Some(compute_policy_signature(
                wordlist_version.as_deref(),
                Some(model_name),
                detection_scope.as_deref(),
            )),
            engine_version: None,
            rule_pack_version: None,
            max_severity,
            violations_count: violations.len() as i64,
            transcripts,
            violations,
            full_text,
            status: "completed".to_string(),
        }],
    };
    post_manual_scan_batch(&Client::new(), &config, &payload).await
}

fn resolve_file_identity(tracked: &TrackedEdgeTask) -> Result<(i64, String)> {
    if let (Some(file_size), Some(file_mtime)) = (tracked.file_size, tracked.file_mtime.clone()) {
        return Ok((file_size, file_mtime));
    }
    let metadata = fs::metadata(&tracked.video_path)
        .with_context(|| format!("read file metadata failed: {}", tracked.video_path))?;
    let modified = metadata.modified().ok();
    let file_mtime = tracked.file_mtime.clone().unwrap_or_else(|| {
        modified
            .map(|value| chrono::DateTime::<chrono::Utc>::from(value).to_rfc3339())
            .unwrap_or_else(|| chrono::Utc::now().to_rfc3339())
    });
    Ok((tracked.file_size.unwrap_or(metadata.len() as i64), file_mtime))
}

fn normalize_video_path(value: &str) -> String {
    value.trim().replace('\\', "/").to_lowercase()
}

fn load_wordlist_version(db: &DbState, task_id: &str) -> Result<Option<String>> {
    let conn = db
        .conn
        .lock()
        .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
    let value = conn
        .query_row(
            "SELECT word_lib_ver FROM tasks WHERE id = ?1 LIMIT 1",
            params![task_id],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    Ok(value)
}

fn load_transcripts(db: &DbState, task_id: &str) -> Result<Vec<EdgeTaskTranscriptItem>> {
    let conn = db
        .conn
        .lock()
        .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
    let mut stmt = conn.prepare(
        "SELECT seg_index, start_ms, end_ms, text FROM transcripts WHERE task_id = ?1 ORDER BY seg_index ASC",
    )?;
    let rows = stmt
        .query_map(params![task_id], |row| {
            Ok(EdgeTaskTranscriptItem {
                seg_index: row.get(0)?,
                start_ms: row.get(1)?,
                end_ms: row.get(2)?,
                text: row.get(3)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_violations(db: &DbState, task_id: &str) -> Result<Vec<EdgeTaskResultViolationItem>> {
    let conn = db
        .conn
        .lock()
        .map_err(|err| anyhow::anyhow!("DB_WRITE_FAILED: {}", err))?;
    let mut stmt = conn.prepare(
        "SELECT word, category, severity, context, start_ms, end_ms, seg_index
         FROM violations WHERE task_id = ?1 ORDER BY id ASC",
    )?;
    let rows = stmt
        .query_map(params![task_id], |row| {
            Ok(EdgeTaskResultViolationItem {
                word: row.get(0)?,
                category: row.get(1)?,
                severity: row.get(2)?,
                context: row.get(3)?,
                start_ms: row.get(4)?,
                end_ms: row.get(5)?,
                seg_index: row.get(6)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn trim_optional(value: Option<String>) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

fn normalize_or_default(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn should_start_agent(config: &EdgeAgentConfig, force_autostart: bool) -> bool {
    config.enabled
        && !config.center_api_base.trim().is_empty()
        && (config.auto_start || force_autostart)
}

fn normalize_path(raw: &str) -> String {
    raw.replace('\\', "/").to_ascii_lowercase()
}

fn default_machine_name() -> Option<String> {
    env::var("COMPUTERNAME")
        .ok()
        .or_else(|| env::var("HOSTNAME").ok())
        .and_then(|value| trim_optional(Some(value)))
}

fn local_ip_address() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    socket.local_addr().ok().map(|addr| addr.ip().to_string())
}

fn is_truthy(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let (hour, minute) = raw.split_once(':')?;
    let hour = hour.parse::<u32>().ok()?;
    let minute = minute.parse::<u32>().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((hour, minute))
}

fn minutes_since_midnight(hour: u32, minute: u32) -> u32 {
    hour * 60 + minute
}

fn is_in_schedule_window(window: &EdgeScheduleWindow, now: chrono::DateTime<Local>) -> bool {
    if !window.enabled {
        return true;
    }
    let Some((start_hour, start_minute)) = parse_hhmm(&window.start) else {
        return true;
    };
    let Some((end_hour, end_minute)) = parse_hhmm(&window.end) else {
        return true;
    };

    let current = minutes_since_midnight(now.hour(), now.minute());
    let start = minutes_since_midnight(start_hour, start_minute);
    let end = minutes_since_midnight(end_hour, end_minute);
    if start == end {
        return true;
    }
    if start < end {
        current >= start && current < end
    } else {
        current >= start || current < end
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_result_payload, choose_local_task_model, choose_model_policy, format_status_error,
        edge_agent_runtime_paths, is_in_schedule_window, map_local_status_to_center_status, normalize_path,
        run_headless_agent_self_check, should_claim_more_tasks, should_start_agent, EdgeAgentConfig,
        EdgeClaimTask, EdgeResourceSnapshot, EdgeScheduleWindow, LocalTaskSnapshot, ModelPolicy,
        TrackedEdgeTask,
    };
    use crate::db::{schema, DbState};
    use chrono::{Local, TimeZone};
    use rusqlite::params;

    #[test]
    fn schedule_window_supports_overnight_range() {
        let window = EdgeScheduleWindow {
            start: "19:00".into(),
            end: "09:00".into(),
            timezone: None,
            enabled: true,
        };
        let evening = Local
            .with_ymd_and_hms(2026, 4, 8, 20, 0, 0)
            .single()
            .expect("valid evening timestamp");
        let morning = Local
            .with_ymd_and_hms(2026, 4, 9, 8, 30, 0)
            .single()
            .expect("valid morning timestamp");
        let noon = Local
            .with_ymd_and_hms(2026, 4, 8, 12, 0, 0)
            .single()
            .expect("valid noon timestamp");

        assert!(is_in_schedule_window(&window, evening));
        assert!(is_in_schedule_window(&window, morning));
        assert!(!is_in_schedule_window(&window, noon));
    }

    #[test]
    fn config_sanitization_applies_defaults() {
        let config = EdgeAgentConfig {
            center_api_base: " http://127.0.0.1:8080/ ".into(),
            preferred_model: " ".into(),
            heartbeat_interval_sec: 1,
            ..EdgeAgentConfig::default()
        }
        .sanitized();

        assert_eq!(config.center_api_base, "http://127.0.0.1:8080");
        assert_eq!(config.preferred_model, "auto");
        assert_eq!(config.heartbeat_interval_sec, 5);
    }

    #[test]
    fn local_status_maps_to_center_contract() {
        assert_eq!(map_local_status_to_center_status("running"), Some("running"));
        assert_eq!(map_local_status_to_center_status("failed"), Some("failed"));
        assert_eq!(map_local_status_to_center_status("canceled"), Some("cancelled"));
        assert_eq!(map_local_status_to_center_status("succeeded"), Some("completed"));
        assert_eq!(map_local_status_to_center_status("queued"), None);
    }

    #[test]
    fn error_formatter_prefers_code_and_message() {
        let snapshot = LocalTaskSnapshot {
            status: "failed".into(),
            error_code: Some("MODEL_NOT_FOUND".into()),
            error_msg: Some("model missing".into()),
        };
        assert_eq!(
            format_status_error(&snapshot).as_deref(),
            Some("MODEL_NOT_FOUND: model missing")
        );
    }

    #[test]
    fn normalize_path_is_case_insensitive_windows_style() {
        assert_eq!(normalize_path(r"D:\Videos\Test.mp4"), "d:/videos/test.mp4");
    }

    #[test]
    fn build_result_payload_uses_local_outputs_and_identity_fields() {
        let conn = rusqlite::Connection::open_in_memory().expect("open in-memory db");
        schema::apply_pragmas(&conn).expect("apply pragmas");
        schema::create_tables(&conn).expect("create tables");
        conn.execute(
            "INSERT INTO tasks (
                id, file_path, file_name, file_size, status, model, word_lib_ver, violation_cnt,
                max_violation_severity, created_at, updated_at, retry_count
             ) VALUES (?1, ?2, ?3, ?4, 'succeeded', ?5, ?6, 1, 3, ?7, ?7, 0)",
            params![
                "task-7c",
                r"D:\clips\demo.mp4",
                "demo.mp4",
                123_i64,
                "medium",
                "wordlib-v1",
                "2026-04-08T20:00:00Z"
            ],
        )
        .expect("insert task");
        conn.execute(
            "INSERT INTO transcripts (task_id, seg_index, start_ms, end_ms, text) VALUES (?1, 0, 0, 1000, ?2)",
            params!["task-7c", "第一句"],
        )
        .expect("insert transcript");
        conn.execute(
            "INSERT INTO violations (task_id, word, category, severity, context, start_ms, end_ms, seg_index)
             VALUES (?1, ?2, ?3, ?4, ?5, 100, 500, 0)",
            params!["task-7c", "违规词", "custom", 3_i64, "第一句"],
        )
        .expect("insert violation");

        let db = DbState::new(conn);
        let tracked = TrackedEdgeTask {
            task_id: "task-7c".into(),
            node_id: "edge-01".into(),
            video_path: r"D:\clips\demo.mp4".into(),
            normalized_video_path: "d:/clips/demo.mp4".into(),
            file_size: Some(123),
            file_mtime: Some("2026-04-08T20:00:00".into()),
            requested_model: Some("medium".into()),
            local_model: Some("medium".into()),
            last_reported_status: Some("completed".into()),
            result_uploaded: false,
        };

        let payload = build_result_payload(&db, &tracked).expect("build result payload");
        assert_eq!(payload.node_id, "edge-01");
        assert_eq!(payload.normalized_video_path, "d:/clips/demo.mp4");
        assert_eq!(payload.file_size, 123);
        assert_eq!(payload.file_mtime, "2026-04-08T20:00:00");
        assert_eq!(payload.wordlist_version.as_deref(), Some("wordlib-v1"));
        assert_eq!(payload.trigger_source.as_deref(), Some("edge_auto"));
        assert_eq!(payload.execution_mode.as_deref(), Some("edge_distributed"));
        assert_eq!(payload.detection_scope.as_deref(), Some("audio"));
        assert!(payload.policy_signature.as_deref().unwrap_or("").len() >= 32);
        assert_eq!(payload.violations_count, 1);
        assert_eq!(payload.max_severity, 3);
        assert_eq!(payload.transcripts.len(), 1);
        assert_eq!(payload.transcripts[0].text, "第一句");
        assert_eq!(payload.violations[0].word, "违规词");
    }

    #[test]
    fn resource_gate_rejects_threshold_boundary() {
        let blocked = EdgeResourceSnapshot {
            cpu_percent: Some(60.0),
            memory_percent: Some(20.0),
            gpu_percent: Some(10.0),
            gpu_vram_percent: Some(10.0),
            gpu_vram_used_mb: Some(100),
            gpu_vram_total_mb: Some(1000),
            running_tasks: 0,
            is_busy: true,
            in_schedule_window: true,
            local_gate_reasons: vec!["cpu_percent_threshold".into()],
            recommended_model: Some("small".into()),
            model_policy_reason: Some("resource_blocked".into()),
            collected_at: "2026-04-08T20:00:00Z".into(),
        };
        let allowed = EdgeResourceSnapshot {
            cpu_percent: Some(59.9),
            memory_percent: Some(74.9),
            gpu_percent: Some(69.9),
            gpu_vram_percent: Some(74.9),
            gpu_vram_used_mb: Some(749),
            gpu_vram_total_mb: Some(1000),
            running_tasks: 0,
            is_busy: false,
            in_schedule_window: true,
            local_gate_reasons: Vec::new(),
            recommended_model: Some("small".into()),
            model_policy_reason: Some("default".into()),
            collected_at: "2026-04-08T20:00:00Z".into(),
        };

        assert!(!should_claim_more_tasks(&blocked));
        assert!(should_claim_more_tasks(&allowed));
    }

    #[test]
    fn should_start_agent_requires_enable_base_url_and_autostart_signal() {
        let base = EdgeAgentConfig {
            enabled: true,
            center_api_base: "http://127.0.0.1:8080".into(),
            auto_start: false,
            ..EdgeAgentConfig::default()
        };
        assert!(!should_start_agent(&base, false));
        assert!(should_start_agent(&base, true));

        let auto = EdgeAgentConfig {
            auto_start: true,
            ..base.clone()
        };
        assert!(should_start_agent(&auto, false));

        let disabled = EdgeAgentConfig {
            enabled: false,
            ..auto
        };
        assert!(!should_start_agent(&disabled, true));
    }

    #[test]
    fn model_policy_blocks_large_v3_for_1060_6g() {
        let config = EdgeAgentConfig {
            preferred_model: "auto".into(),
            gpu_name_override: Some("NVIDIA GeForce GTX 1060".into()),
            gpu_vram_mb_override: Some(6144),
            ..EdgeAgentConfig::default()
        };
        let resource = EdgeResourceSnapshot {
            cpu_percent: Some(10.0),
            memory_percent: Some(10.0),
            gpu_percent: Some(10.0),
            gpu_vram_percent: Some(10.0),
            gpu_vram_used_mb: Some(512),
            gpu_vram_total_mb: Some(6144),
            running_tasks: 0,
            is_busy: false,
            in_schedule_window: true,
            local_gate_reasons: Vec::new(),
            recommended_model: None,
            model_policy_reason: None,
            collected_at: "2026-04-08T20:00:00Z".into(),
        };

        let policy = choose_model_policy(&config, &resource);
        assert!(!policy.supports_large_v3);
        assert_eq!(policy.preferred_model, "small");
    }

    #[test]
    fn local_task_model_downgrades_large_v3_when_policy_forbids_it() {
        let task = EdgeClaimTask {
            id: "task-8d".into(),
            video_path: r"D:\clips\demo.mp4".into(),
            file_size: Some(10),
            file_mtime: Some("2026-04-08T20:00:00Z".into()),
            requested_model: Some("large-v3".into()),
        };
        let policy = ModelPolicy {
            supports_large_v3: false,
            preferred_model: "small".into(),
            reason: "large_v3_blocked".into(),
        };

        assert_eq!(choose_local_task_model(&task, &policy), "medium");
    }

    #[test]
    fn runtime_paths_expose_expected_filenames() {
        let paths = edge_agent_runtime_paths().expect("load edge runtime paths");
        assert!(paths.config_path.ends_with("edge_agent.json"));
        assert!(paths.state_path.ends_with("edge_agent_state.json"));
        assert!(paths.log_path.ends_with("logs/edge-agent.log"));
        assert!(paths.self_check_report_path.ends_with("edge-agent-self-check.json"));
    }

    #[test]
    fn self_check_writes_report_file() {
        let report_path = run_headless_agent_self_check().expect("run self check");
        assert!(report_path.exists());
        let payload = std::fs::read_to_string(&report_path).expect("read self check report");
        let parsed: serde_json::Value = serde_json::from_str(&payload).expect("parse self check report");
        assert_eq!(parsed["config"]["heartbeat_interval_sec"].is_number(), true);
        assert_eq!(parsed["local_claim_gate"]["reasons"].is_array(), true);
    }
}

pub fn compute_policy_signature(
    wordlist_version: Option<&str>,
    model_name: Option<&str>,
    detection_scope: Option<&str>,
) -> String {
    let payload = serde_json::json!({
        "wordlist_version": wordlist_version.unwrap_or(""),
        "model_name": model_name.unwrap_or(""),
        "detection_scope": detection_scope.unwrap_or("audio"),
        "engine_version": "",
        "rule_pack_version": "",
    });
    let encoded = payload.to_string();
    let mut hasher = Sha256::new();
    hasher.update(encoded.as_bytes());
    format!("{:x}", hasher.finalize())
}
