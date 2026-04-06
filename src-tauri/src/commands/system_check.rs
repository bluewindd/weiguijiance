use crate::core::{has_nvidia_gpu, resolve_resource_path};
use crate::core::faster_whisper;
use crate::core::model_manager::ensure_model;
use crate::core::whisper;
use crate::core::word_library;
use crate::db::DbState;
use chrono::Utc;
use std::fs;
use std::process::Command;
use tauri::State;
use uuid::Uuid;
#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, serde::Serialize)]
pub struct CheckItem {
    pub name: String,
    pub status: String,
    pub message: String,
}

#[tauri::command]
pub async fn run_system_check(db_state: State<'_, DbState>) -> Result<Vec<CheckItem>, String> {
    let mut items = Vec::with_capacity(10);

    items.push(check_webview2());
    items.push(check_binary("ffmpeg.exe", "ffmpeg.exe"));
    items.push(check_binary("whisper-cli.exe", "whisper-cli.exe"));
    items.push(check_whisper_runtime());
    items.push(check_faster_whisper_runtime());
    items.push(check_backend().await);
    items.push(check_default_model_file());
    items.push(check_word_library().await);
    items.push(check_sqlite_rw(&db_state));
    items.push(check_output_dir_writable());

    Ok(items)
}

fn check_whisper_runtime() -> CheckItem {
    let whisper_path = resolve_whisper_runtime_path();
    if !whisper_path.exists() {
        return CheckItem {
            name: "WhisperRuntime".into(),
            status: "fail".into(),
            message: "whisper-cli.exe missing".into(),
        };
    }
    let mut cmd = Command::new(&whisper_path);
    cmd.arg("--help");
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW
        cmd.creation_flags(0x08000000);
    }
    match cmd.output() {
        Ok(o) if o.status.success() => {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            if text.contains("--model FNAME") && text.contains("--output-file FNAME") {
                CheckItem {
                    name: "WhisperRuntime".into(),
                    status: "ok".into(),
                    message: "whisper-cli launch ok".into(),
                }
            } else {
                CheckItem {
                    name: "WhisperRuntime".into(),
                    status: "fail".into(),
                    message: "whisper-cli is not ASR CLI binary (wrong exe selected)".into(),
                }
            }
        }
        Ok(o) => CheckItem {
            name: "WhisperRuntime".into(),
            status: "fail".into(),
            message: whisper_runtime_fail_message(o.status.code()),
        },
        Err(e) => CheckItem {
            name: "WhisperRuntime".into(),
            status: "fail".into(),
            message: format!(
                "whisper-cli launch error: {}. Please install Microsoft Visual C++ Redistributable 2015-2022 (x64).",
                e
            ),
        },
    }
}

fn check_webview2() -> CheckItem {
    let hklm = Command::new("reg")
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
            "/v",
            "pv",
        ])
        .output();
    if matches!(hklm, Ok(o) if o.status.success()) {
        return CheckItem {
            name: "WebView2".into(),
            status: "ok".into(),
            message: "registry key found in HKLM".into(),
        };
    }
    let hkcu = Command::new("reg")
        .args([
            "query",
            r"HKCU\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
            "/v",
            "pv",
        ])
        .output();
    if matches!(hkcu, Ok(o) if o.status.success()) {
        return CheckItem {
            name: "WebView2".into(),
            status: "ok".into(),
            message: "registry key found in HKCU".into(),
        };
    }

    let runtime_paths = [
        std::env::var("ProgramFiles(x86)")
            .ok()
            .map(|v| {
                std::path::PathBuf::from(v)
                    .join("Microsoft")
                    .join("EdgeWebView")
                    .join("Application")
            }),
        std::env::var("LOCALAPPDATA")
            .ok()
            .map(|v| {
                std::path::PathBuf::from(v)
                    .join("Microsoft")
                    .join("EdgeWebView")
                    .join("Application")
            }),
    ];

    for base in runtime_paths.into_iter().flatten() {
        if let Ok(entries) = std::fs::read_dir(&base) {
            for entry in entries.flatten() {
                let exe = entry.path().join("msedgewebview2.exe");
                if exe.is_file() {
                    return CheckItem {
                        name: "WebView2".into(),
                        status: "ok".into(),
                        message: format!("runtime found: {}", exe.display()),
                    };
                }
            }
        }
    }

    CheckItem {
        name: "WebView2".into(),
        status: "warn".into(),
        message: "registry key not found (runtime probe failed)".into(),
    }
}

fn check_faster_whisper_runtime() -> CheckItem {
    let probe = faster_whisper::probe_runtime();
    CheckItem {
        name: "FasterWhisper".into(),
        status: if probe.ok { "ok" } else { "warn" }.into(),
        message: if probe.ok {
            format!("available: {}", probe.message)
        } else {
            format!(
                "{}; only needed when ASR引擎选择 faster-whisper",
                probe.message
            )
        },
    }
}

fn check_binary(name: &str, file: &str) -> CheckItem {
    let p = resolve_resource_path(file);
    if p.exists() {
        CheckItem {
            name: name.into(),
            status: "ok".into(),
            message: p.display().to_string(),
        }
    } else {
        CheckItem {
            name: name.into(),
            status: "fail".into(),
            message: format!("not found: {}", p.display()),
        }
    }
}

async fn check_backend() -> CheckItem {
    let whisper_path = resolve_whisper_runtime_path();
    if !whisper_path.exists() {
        return CheckItem {
            name: "Backend".into(),
            status: "fail".into(),
            message: "whisper runtime missing for backend probe".into(),
        };
    }
    let model_path = match ensure_model("small").await {
        Ok(p) => p,
        Err(e) => {
            return CheckItem {
                name: "Backend".into(),
                status: "warn".into(),
                message: format!("small model unavailable: {}", e),
            };
        }
    };
    let backend = whisper::detect_backend(&whisper_path, &model_path).await;
    CheckItem {
        name: "Backend".into(),
        status: "ok".into(),
        message: match backend {
            whisper::Backend::Cuda => "cuda",
            whisper::Backend::Vulkan => "vulkan",
            whisper::Backend::Cpu => "cpu",
        }
        .into(),
    }
}

fn resolve_whisper_runtime_path() -> std::path::PathBuf {
    let cuda_path = resolve_resource_path("cuda_dlls/whisper-cli-cuda.exe");
    if has_nvidia_gpu() && cuda_path.exists() {
        return cuda_path;
    }
    resolve_resource_path("whisper-cli.exe")
}

fn check_default_model_file() -> CheckItem {
    let p = resolve_resource_path("models/ggml-small.bin");
    if p.exists() {
        CheckItem {
            name: "DefaultModel".into(),
            status: "ok".into(),
            message: "ggml-small.bin exists".into(),
        }
    } else {
        CheckItem {
            name: "DefaultModel".into(),
            status: "warn".into(),
            message: "ggml-small.bin not bundled (will use local/shared model)".into(),
        }
    }
}

async fn check_word_library() -> CheckItem {
    match word_library::load_word_library().await {
        Ok(lib) => CheckItem {
            name: "WordLibrary".into(),
            status: if lib.source == "default" { "warn" } else { "ok" }.into(),
            message: format!("source={}, version={}", lib.source, lib.version),
        },
        Err(e) => CheckItem {
            name: "WordLibrary".into(),
            status: "fail".into(),
            message: e.to_string(),
        },
    }
}

fn check_sqlite_rw(db_state: &State<'_, DbState>) -> CheckItem {
    let conn = match db_state.conn.lock() {
        Ok(c) => c,
        Err(e) => {
            return CheckItem {
                name: "SQLite".into(),
                status: "fail".into(),
                message: format!("lock failed: {}", e),
            };
        }
    };
    let task_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let insert_task = conn.execute(
        "INSERT INTO tasks (id, file_path, file_name, status, created_at, updated_at)
         VALUES (?1, ?2, ?3, 'queued', ?4, ?4)",
        rusqlite::params![task_id, "check.tmp", "check.tmp", now],
    );
    if let Err(e) = insert_task {
        return CheckItem {
            name: "SQLite".into(),
            status: "fail".into(),
            message: format!("insert task failed: {}", e),
        };
    }
    let insert_log = conn.execute(
        "INSERT INTO task_logs (task_id, phase, level, message, timestamp)
         VALUES (?1, 'check', 'info', 'system-check', ?2)",
        rusqlite::params![task_id, now],
    );
    if let Err(e) = insert_log {
        let _ = conn.execute("DELETE FROM tasks WHERE id = ?1", rusqlite::params![task_id]);
        return CheckItem {
            name: "SQLite".into(),
            status: "fail".into(),
            message: format!("insert log failed: {}", e),
        };
    }
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(1) FROM task_logs WHERE task_id = ?1",
            rusqlite::params![task_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let _ = conn.execute("DELETE FROM task_logs WHERE task_id = ?1", rusqlite::params![task_id]);
    let _ = conn.execute("DELETE FROM tasks WHERE id = ?1", rusqlite::params![task_id]);
    if count > 0 {
        CheckItem {
            name: "SQLite".into(),
            status: "ok".into(),
            message: "read/write ok".into(),
        }
    } else {
        CheckItem {
            name: "SQLite".into(),
            status: "fail".into(),
            message: "log row not found".into(),
        }
    }
}

fn check_output_dir_writable() -> CheckItem {
    let base = std::env::var("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    let dir = base.join("violation-detector").join("temp");
    if let Err(e) = fs::create_dir_all(&dir) {
        return CheckItem {
            name: "OutputDir".into(),
            status: "fail".into(),
            message: format!("create dir failed: {}", e),
        };
    }
    let probe = dir.join(format!("write_probe_{}.tmp", Uuid::new_v4()));
    match fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            CheckItem {
                name: "OutputDir".into(),
                status: "ok".into(),
                message: "writable".into(),
            }
        }
        Err(e) => CheckItem {
            name: "OutputDir".into(),
            status: "fail".into(),
            message: format!("write failed: {}", e),
        },
    }
}

fn whisper_runtime_fail_message(code: Option<i32>) -> String {
    match code {
        Some(-1073741515) => "whisper-cli launch failed (0xC0000135 / missing dll). Please install Microsoft Visual C++ Redistributable 2015-2022 (x64).".into(),
        Some(-1073741819) => "whisper-cli launch failed (0xC0000005 / access violation). On some PCs this is caused by old GPU driver or CUDA runtime mismatch. Please update GPU driver, then install/repair Microsoft Visual C++ Redistributable 2015-2022 (x64).".into(),
        _ => format!(
            "whisper-cli launch failed (code={:?}). Please install/repair Microsoft Visual C++ Redistributable 2015-2022 (x64).",
            code
        ),
    }
}
