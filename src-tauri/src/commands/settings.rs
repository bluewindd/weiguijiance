use crate::db::queries::{get_app_setting, upsert_app_setting};
use crate::db::DbState;
use tauri::State;

const SETTINGS_KEY: &str = "ui_settings_v1";

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub default_model: String,
    pub default_mode: String,
    pub asr_engine: Option<String>,
    pub throughput_preset: Option<String>,
    pub auto_check_update: bool,
    pub skipped_update_version: Option<String>,
    pub path_batch_input: Option<String>,
    pub path_scan_recursive: Option<bool>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            default_model: "small".into(),
            default_mode: "detect".into(),
            asr_engine: Some("whisper-cli".into()),
            throughput_preset: Some("balanced".into()),
            auto_check_update: true,
            skipped_update_version: None,
            path_batch_input: Some(String::new()),
            path_scan_recursive: Some(true),
        }
    }
}

#[tauri::command]
pub async fn get_app_settings(db_state: State<'_, DbState>) -> Result<AppSettings, String> {
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    let raw = get_app_setting(&conn, SETTINGS_KEY).map_err(|e| e.to_string())?;
    let parsed = raw
        .as_deref()
        .and_then(|text| serde_json::from_str::<AppSettings>(text).ok())
        .unwrap_or_default();
    Ok(sanitize_settings(parsed))
}

#[tauri::command]
pub async fn save_app_settings(
    db_state: State<'_, DbState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let sanitized = sanitize_settings(settings);
    let payload = serde_json::to_string(&sanitized).map_err(|e| format!("SETTINGS_INVALID: {}", e))?;
    let conn = db_state
        .conn
        .lock()
        .map_err(|e| format!("DB_WRITE_FAILED: {}", e))?;
    upsert_app_setting(&conn, SETTINGS_KEY, &payload).map_err(|e| e.to_string())?;
    Ok(sanitized)
}

fn sanitize_settings(input: AppSettings) -> AppSettings {
    let default_model = match input.default_model.as_str() {
        "large-v3-turbo" => "large-v3-turbo".to_string(),
        _ => "small".to_string(),
    };
    let default_mode = match input.default_mode.as_str() {
        "transcribe" => "transcribe".to_string(),
        _ => "detect".to_string(),
    };
    let asr_engine = match input.asr_engine.as_deref() {
        Some("faster-whisper") => Some("faster-whisper".to_string()),
        _ => Some("whisper-cli".to_string()),
    };
    let throughput_preset = match input.throughput_preset.as_deref() {
        Some("stable") => Some("stable".to_string()),
        Some("turbo") => Some("turbo".to_string()),
        _ => Some("balanced".to_string()),
    };
    let skipped_update_version = input
        .skipped_update_version
        .and_then(|v| {
            let trimmed = v.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });
    let path_batch_input = input.path_batch_input.map(|v| v.trim().to_string());
    let path_scan_recursive = Some(input.path_scan_recursive.unwrap_or(true));
    AppSettings {
        default_model,
        default_mode,
        asr_engine,
        throughput_preset,
        auto_check_update: input.auto_check_update,
        skipped_update_version,
        path_batch_input,
        path_scan_recursive,
    }
}
