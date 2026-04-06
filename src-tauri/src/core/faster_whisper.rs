use crate::core::has_nvidia_gpu;
use crate::core::resolve_resource_path;
use crate::core::whisper::{Backend, Offsets, Segment, TranscribeResult};
use anyhow::{anyhow, bail, Result};
use lazy_static::lazy_static;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

lazy_static! {
    static ref WORKER: Mutex<Option<WorkerState>> = Mutex::new(None);
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeProbe {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone)]
struct PythonRuntime {
    program: String,
    source: &'static str,
    home: Option<PathBuf>,
}

struct WorkerState {
    model: String,
    device: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

#[derive(Debug, Deserialize)]
struct WorkerResponse {
    id: Option<String>,
    backend: Option<String>,
    transcription: Option<Vec<WorkerSegment>>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WorkerSegment {
    offsets: WorkerOffsets,
    text: String,
}

#[derive(Debug, Deserialize)]
struct WorkerOffsets {
    from: i64,
    to: i64,
}

pub fn probe_runtime() -> RuntimeProbe {
    let Some(runtime) = resolve_python_runtime() else {
        return RuntimeProbe {
            ok: false,
            message: "python runtime not found; place bundled runtime under resources/python_runtime or keep ASR引擎=whisper-cli"
                .into(),
        };
    };

    let mut cmd = std::process::Command::new(&runtime.program);
    cmd.args(["-c", "import faster_whisper"]);
    apply_python_runtime_env_std(&mut cmd, &runtime);
    hide_console_window_std(&mut cmd);
    match cmd.output() {
        Ok(o) if o.status.success() => RuntimeProbe {
            ok: true,
            message: format!("ready ({})", runtime.source),
        },
        Ok(o) => RuntimeProbe {
            ok: false,
            message: format!(
                "runtime={} import failed (code={:?}) stderr={}",
                runtime.source,
                o.status.code(),
                tail_lines(&String::from_utf8_lossy(&o.stderr), 2)
            ),
        },
        Err(e) => RuntimeProbe {
            ok: false,
            message: format!("runtime={} launch error: {}", runtime.source, e),
        },
    }
}

pub async fn transcribe(
    model: &str,
    audio_wav: &Path,
    backend_hint: Option<Backend>,
    cancel_token: Option<&CancellationToken>,
) -> Result<TranscribeResult> {
    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        bail!("TASK_CANCELED");
    }

    let device = choose_device(backend_hint);
    let model_name = map_model_name(model).to_string();

    let mut guard = WORKER.lock().await;
    ensure_worker(&mut guard, &model_name, device).await?;
    let worker = guard
        .as_mut()
        .ok_or_else(|| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: worker unavailable"))?;

    let req_id = Uuid::new_v4().to_string();
    let request_line = serde_json::json!({
        "id": req_id,
        "audio_path": audio_wav.to_string_lossy().to_string(),
        "language": "zh",
        "beam_size": 5
    })
    .to_string()
        + "\n";
    worker
        .stdin
        .write_all(request_line.as_bytes())
        .await
        .map_err(|e| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: request write failed: {}", e))?;
    worker
        .stdin
        .flush()
        .await
        .map_err(|e| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: request flush failed: {}", e))?;

    loop {
        let mut line = String::new();
        let read_res = if let Some(token) = cancel_token {
            tokio::select! {
                _ = token.cancelled() => {
                    shutdown_worker(&mut guard).await;
                    bail!("TASK_CANCELED");
                }
                result = worker.stdout.read_line(&mut line) => result,
            }
        } else {
            worker.stdout.read_line(&mut line).await
        };

        let n = read_res.map_err(|e| anyhow!("FASTER_WHISPER_ASR_FAILED: read failed: {}", e))?;
        if n == 0 {
            shutdown_worker(&mut guard).await;
            bail!("FASTER_WHISPER_ASR_FAILED: worker exited unexpectedly");
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp: WorkerResponse = serde_json::from_str(trimmed).map_err(|e| {
            anyhow!(
                "FASTER_WHISPER_PARSE_ERROR: {} ; line={}",
                e,
                tail_lines(trimmed, 1)
            )
        })?;

        if resp.id.as_deref() != Some(req_id.as_str()) {
            continue;
        }

        if let Some(err) = resp.error {
            bail!("FASTER_WHISPER_ASR_FAILED: {}", err);
        }
        let backend = match resp.backend.as_deref() {
            Some("cuda") => Backend::Cuda,
            _ => Backend::Cpu,
        };
        let segments = resp
            .transcription
            .unwrap_or_default()
            .into_iter()
            .map(|s| Segment {
                offsets: Offsets {
                    from: s.offsets.from.max(0),
                    to: s.offsets.to.max(0),
                },
                text: s.text,
            })
            .collect();
        return Ok(TranscribeResult { segments, backend });
    }
}

async fn ensure_worker(
    slot: &mut Option<WorkerState>,
    model: &str,
    device: &str,
) -> Result<()> {
    if let Some(worker) = slot.as_mut() {
        let healthy = match worker.child.try_wait() {
            Ok(None) => true,
            _ => false,
        };
        if healthy && worker.model == model && worker.device == device {
            return Ok(());
        }
    }
    shutdown_worker(slot).await;

    let runtime = resolve_python_runtime().ok_or_else(|| {
        anyhow!(
            "FASTER_WHISPER_LAUNCH_FAILED: python runtime not found; bundle resources/python_runtime/python.exe or switch engine to whisper-cli"
        )
    })?;

    let mut cmd = Command::new(&runtime.program);
    cmd.args(["-u", "-c", FASTER_WHISPER_WORKER_SCRIPT, model, device])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_console_window(&mut cmd);
    apply_python_runtime_env_tokio(&mut cmd, &runtime);

    let mut child = cmd.spawn().map_err(|e| {
        anyhow!(
            "FASTER_WHISPER_LAUNCH_FAILED: runtime={} err={}",
            runtime.source,
            e
        )
    })?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: cannot open stdin"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: cannot open stdout"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: cannot open stderr"))?;

    // Wait for worker ready line quickly.
    let mut stdout_reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let ready_read = tokio::time::timeout(Duration::from_secs(20), stdout_reader.read_line(&mut ready_line))
        .await
        .map_err(|_| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: startup timeout"))?
        .map_err(|e| anyhow!("FASTER_WHISPER_LAUNCH_FAILED: startup read failed: {}", e))?;
    if ready_read == 0 {
        let mut stderr_text = String::new();
        let _ = stderr.read_to_string(&mut stderr_text).await;
        return Err(anyhow!(
            "FASTER_WHISPER_LAUNCH_FAILED: worker exited; stderr={}",
            tail_lines(&stderr_text, 4)
        ));
    }
    let ready: WorkerResponse = serde_json::from_str(ready_line.trim()).map_err(|e| {
        anyhow!(
            "FASTER_WHISPER_LAUNCH_FAILED: invalid ready response: {} ; line={}",
            e,
            ready_line.trim()
        )
    })?;
    if let Some(err) = ready.error {
        return Err(anyhow!("FASTER_WHISPER_LAUNCH_FAILED: {}", err));
    }

    *slot = Some(WorkerState {
        model: model.to_string(),
        device: device.to_string(),
        child,
        stdin,
        stdout: stdout_reader,
    });
    Ok(())
}

async fn shutdown_worker(slot: &mut Option<WorkerState>) {
    if let Some(mut worker) = slot.take() {
        let _ = worker.child.kill().await;
        let _ = worker.child.wait().await;
    }
}

fn choose_device(backend_hint: Option<Backend>) -> &'static str {
    match backend_hint {
        Some(Backend::Cpu) => "cpu",
        Some(Backend::Cuda) | Some(Backend::Vulkan) => "cuda",
        None => {
            if has_nvidia_gpu() {
                "cuda"
            } else {
                "cpu"
            }
        }
    }
}

fn map_model_name(raw: &str) -> &str {
    let model = raw.split(':').next().unwrap_or(raw);
    match model {
        "large-v3-turbo" => "turbo",
        "small" => "small",
        other => other,
    }
}

fn resolve_python_runtime() -> Option<PythonRuntime> {
    if let Ok(explicit) = std::env::var("VD_PYTHON_RUNTIME") {
        let p = PathBuf::from(explicit.trim_matches('"'));
        if p.exists() {
            let home = p.parent().map(|v| v.to_path_buf());
            return Some(PythonRuntime {
                program: p.to_string_lossy().to_string(),
                source: "env:VD_PYTHON_RUNTIME",
                home,
            });
        }
    }

    let bundled = resolve_resource_path("python_runtime/python.exe");
    if bundled.exists() {
        let home = bundled.parent().map(|v| v.to_path_buf());
        return Some(PythonRuntime {
            program: bundled.to_string_lossy().to_string(),
            source: "bundle:python_runtime",
            home,
        });
    }

    Some(PythonRuntime {
        program: "python".to_string(),
        source: "system:python",
        home: None,
    })
}

fn apply_python_runtime_env_tokio(cmd: &mut Command, runtime: &PythonRuntime) {
    cmd.env("PYTHONUTF8", "1");
    cmd.env("PYTHONIOENCODING", "utf-8");
    if let Some(home) = &runtime.home {
        cmd.env("PYTHONHOME", home);
    }
}

fn apply_python_runtime_env_std(cmd: &mut std::process::Command, runtime: &PythonRuntime) {
    cmd.env("PYTHONUTF8", "1");
    cmd.env("PYTHONIOENCODING", "utf-8");
    if let Some(home) = &runtime.home {
        cmd.env("PYTHONHOME", home);
    }
}

fn tail_lines(text: &str, n: usize) -> String {
    text.lines()
        .rev()
        .take(n)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ")
}

#[cfg(windows)]
fn hide_console_window(cmd: &mut Command) {
    cmd.creation_flags(0x08000000);
}

#[cfg(not(windows))]
fn hide_console_window(_cmd: &mut Command) {}

#[cfg(windows)]
fn hide_console_window_std(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000);
}

#[cfg(not(windows))]
fn hide_console_window_std(_cmd: &mut std::process::Command) {}

const FASTER_WHISPER_WORKER_SCRIPT: &str = r#"
import json
import sys
import traceback

try:
    from faster_whisper import WhisperModel
except Exception as e:
    print(json.dumps({"error": f"import faster_whisper failed: {e}"}), flush=True)
    sys.exit(86)

model_name = sys.argv[1]
device = sys.argv[2]
compute_type = "float16" if device == "cuda" else "int8"

try:
    model = WhisperModel(model_name, device=device, compute_type=compute_type)
except Exception as e:
    print(json.dumps({"error": f"load model failed: {e}"}), flush=True)
    sys.exit(87)

print(json.dumps({"id": "ready", "backend": device}), flush=True)

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req_id = None
    try:
        req = json.loads(line)
        req_id = req.get("id")
        audio_path = req["audio_path"]
        language = req.get("language", "zh")
        beam_size = int(req.get("beam_size", 5))
        segments, _ = model.transcribe(audio_path, language=language, beam_size=beam_size, vad_filter=False)
        rows = []
        for seg in segments:
            rows.append({
                "offsets": {
                    "from": int(max(0, round(float(seg.start) * 1000))),
                    "to": int(max(0, round(float(seg.end) * 1000))),
                },
                "text": (seg.text or "").strip(),
            })
        print(json.dumps({"id": req_id, "backend": device, "transcription": rows}, ensure_ascii=False), flush=True)
    except Exception as e:
        err = f"{e.__class__.__name__}: {e}"
        print(json.dumps({"id": req_id, "error": err}, ensure_ascii=False), flush=True)
"#;
