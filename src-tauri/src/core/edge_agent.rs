use anyhow::{Context, Result};
use chrono::{Local, Timelike};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::fs;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::runtime::Builder;
use tokio::time::sleep;

const CONFIG_ENV_KEY: &str = "VIDEO_GUARD_EDGE_AGENT_CONFIG";
const AUTOSTART_ENV_KEY: &str = "VIDEO_GUARD_AGENT_AUTOSTART";
const DEFAULT_HEARTBEAT_INTERVAL_SEC: u64 = 30;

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
            preferred_model: "small".into(),
            heartbeat_interval_sec: DEFAULT_HEARTBEAT_INTERVAL_SEC,
            schedule_window: EdgeScheduleWindow::default(),
            gpu_name_override: None,
            gpu_vram_mb_override: None,
            supports_large_v3: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone)]
struct AgentEnvelope {
    base_url: String,
    register: EdgeRegisterRequest,
    heartbeat: EdgeHeartbeatRequest,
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
        self.center_api_base = self
            .center_api_base
            .trim()
            .trim_end_matches('/')
            .to_string();
        self.api_key = trim_optional(self.api_key);
        self.node_id = trim_optional(self.node_id);
        self.editor_name = trim_optional(self.editor_name);
        self.machine_name = trim_optional(self.machine_name);
        self.gpu_name_override = trim_optional(self.gpu_name_override);
        self.preferred_model = normalize_or_default(&self.preferred_model, "small");
        self.heartbeat_interval_sec = self.heartbeat_interval_sec.max(5);
        self.schedule_window.start = normalize_or_default(&self.schedule_window.start, "19:00");
        self.schedule_window.end = normalize_or_default(&self.schedule_window.end, "09:00");
        self
    }

    fn effective_node_id(&self) -> String {
        if let Some(node_id) = self
            .node_id
            .as_ref()
            .filter(|value| !value.trim().is_empty())
        {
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

pub fn maybe_start_background_agent() {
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
    let should_start = config.enabled
        && !config.center_api_base.trim().is_empty()
        && (config.auto_start || force_autostart);
    if !should_start {
        return;
    }

    tauri::async_runtime::spawn(async move {
        if let Err(err) = run_loop(path, true).await {
            log::warn!("background edge agent stopped: {}", err);
        }
    });
}

pub fn run_headless_agent() -> Result<()> {
    let (_, path) = EdgeAgentConfig::load_or_create()?;
    let runtime = Builder::new_multi_thread().enable_all().build()?;
    runtime.block_on(run_loop(path, false))
}

async fn run_loop(config_path: PathBuf, background_mode: bool) -> Result<()> {
    let client = Client::builder().timeout(Duration::from_secs(15)).build()?;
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

        let envelope = build_envelope(&config)?;
        if !registered {
            match post_register(&client, &config, &envelope).await {
                Ok(next_interval) => {
                    registered = true;
                    log::info!("edge node registered: {}", envelope.register.node_id);
                    if next_interval > 0 {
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

        sleep(Duration::from_secs(config.heartbeat_interval_sec)).await;
    }
}

fn build_envelope(config: &EdgeAgentConfig) -> Result<AgentEnvelope> {
    let node_id = config.effective_node_id();
    let machine_name = config
        .machine_name
        .clone()
        .or_else(default_machine_name)
        .context("machine name is unavailable")?;
    let ip_address = local_ip_address();
    let now = chrono::Utc::now().to_rfc3339();
    let in_schedule_window = is_in_schedule_window(&config.schedule_window, Local::now());
    let resource = EdgeResourceSnapshot {
        cpu_percent: None,
        memory_percent: None,
        gpu_percent: None,
        gpu_vram_percent: None,
        gpu_vram_used_mb: None,
        gpu_vram_total_mb: config.gpu_vram_mb_override,
        running_tasks: 0,
        is_busy: false,
        in_schedule_window,
        collected_at: now.clone(),
    };
    let supports_large_v3 = config
        .supports_large_v3
        .unwrap_or_else(crate::core::has_nvidia_gpu);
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
        gpu_vram_mb: config.gpu_vram_mb_override,
        supports_large_v3,
        preferred_model: config.preferred_model.clone(),
        schedule_window: config.schedule_window.clone(),
        resource: resource.clone(),
    };
    let heartbeat = EdgeHeartbeatRequest {
        node_id,
        status: "online".into(),
        ip_address,
        running_tasks: resource.running_tasks,
        is_busy: resource.is_busy,
        in_schedule_window,
        heartbeat_at: now,
        resource,
    };
    Ok(AgentEnvelope {
        base_url: config.center_api_base.trim_end_matches('/').to_string(),
        register,
        heartbeat,
    })
}

async fn post_register(
    client: &Client,
    config: &EdgeAgentConfig,
    envelope: &AgentEnvelope,
) -> Result<u64> {
    let response = client
        .post(format!("{}/api/edge/register", envelope.base_url))
        .headers(build_headers(config)?)
        .json(&envelope.register)
        .send()
        .await?;
    parse_success_response(response).await
}

async fn post_heartbeat(
    client: &Client,
    config: &EdgeAgentConfig,
    envelope: &AgentEnvelope,
) -> Result<()> {
    let response = client
        .post(format!("{}/api/edge/heartbeat", envelope.base_url))
        .headers(build_headers(config)?)
        .json(&envelope.heartbeat)
        .send()
        .await?;
    let _ = parse_success_response(response).await?;
    Ok(())
}

fn build_headers(config: &EdgeAgentConfig) -> Result<reqwest::header::HeaderMap> {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(api_key) = config
        .api_key
        .as_ref()
        .filter(|value| !value.trim().is_empty())
    {
        headers.insert(
            "X-API-Key",
            reqwest::header::HeaderValue::from_str(api_key.trim())
                .context("invalid X-API-Key header value")?,
        );
    }
    Ok(headers)
}

async fn parse_success_response(response: reqwest::Response) -> Result<u64> {
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("HTTP {}: {}", status, body);
    }
    let payload = serde_json::from_str::<Value>(&body).unwrap_or(Value::Null);
    if payload
        .get("success")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        let interval = payload
            .get("next_heartbeat_in_sec")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        return Ok(interval);
    }
    anyhow::bail!("unexpected edge response: {}", body)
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
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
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
    use super::{is_in_schedule_window, EdgeAgentConfig, EdgeScheduleWindow};
    use chrono::{Local, TimeZone};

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
        assert_eq!(config.preferred_model, "small");
        assert_eq!(config.heartbeat_interval_sec, 5);
    }
}
