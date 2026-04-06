use anyhow::{anyhow, bail, Result};
use encoding_rs::GBK;
use serde::Deserialize;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use tokio::io::AsyncReadExt;

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Cuda,
    Vulkan,
    Cpu,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WhisperOutput {
    pub transcription: Vec<Segment>,
}

#[derive(Debug, Clone)]
pub struct TranscribeResult {
    pub segments: Vec<Segment>,
    pub backend: Backend,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Segment {
    pub offsets: Offsets,
    pub text: String,
}

#[derive(Debug, Deserialize, Clone)]
pub struct Offsets {
    pub from: i64,
    pub to: i64,
}

#[derive(Debug, Clone, Copy)]
pub enum ErrorCode {
    WhisperTimeout,
}

pub async fn transcribe(
    whisper_path: &Path,
    model_path: &Path,
    audio_wav: &Path,
    output_base: &Path,
    backend_hint: Option<Backend>,
    cancel_token: Option<&CancellationToken>,
) -> Result<TranscribeResult> {
    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        bail!("TASK_CANCELED");
    }

    let mut cmd = Command::new(whisper_path);
    cmd.args([
        "-m",
        &model_path.to_string_lossy(),
        "-f",
        &audio_wav.to_string_lossy(),
        "--language",
        "zh",
        "-oj",
        "-ojf",
        "-of",
        &output_base.to_string_lossy(),
        "--threads",
        "4",
        "--beam-size",
        "5",
    ]);
    if let Some(backend) = backend_hint {
        match backend {
            Backend::Vulkan => {
                cmd.arg("--vulkan");
            }
            Backend::Cpu => {
                cmd.arg("--no-gpu");
            }
            Backend::Cuda => {}
        }
    }
    cmd
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    hide_console_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| {
        anyhow!(
            "WHISPER_LAUNCH_FAILED: {}{}",
            e,
            windows_runtime_hint(None)
        )
    })?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let status = if let Some(token) = cancel_token {
        tokio::select! {
            _ = token.cancelled() => {
                let _ = child.kill().await;
                bail!("TASK_CANCELED");
            }
            result = tokio::time::timeout(Duration::from_secs(180), child.wait()) => {
                result.map_err(|_| anyhow!("{:?}", ErrorCode::WhisperTimeout))??
            }
        }
    } else {
        tokio::time::timeout(Duration::from_secs(180), child.wait())
            .await
            .map_err(|_| anyhow!("{:?}", ErrorCode::WhisperTimeout))??
    };

    let mut stdout_raw = Vec::new();
    if let Some(mut pipe) = stdout_pipe.take() {
        let _ = pipe.read_to_end(&mut stdout_raw).await;
    }
    let mut stderr_raw = Vec::new();
    if let Some(mut pipe) = stderr_pipe.take() {
        let _ = pipe.read_to_end(&mut stderr_raw).await;
    }
    let stdout_text = String::from_utf8_lossy(&stdout_raw).to_string();
    let stderr_text = String::from_utf8_lossy(&stderr_raw).to_string();

    if !status.success() {
        let code = status.code();
        bail!(
            "WHISPER_ASR_FAILED: code={:?}; {}{}",
            code,
            tail_lines(&stderr_text, 4),
            windows_runtime_hint(code)
        );
    }

    let json_path = output_base.with_extension("json");
    let mut chosen_json = json_path.clone();
    if !chosen_json.exists() {
        // Some whisper builds may emit a different output path; try to parse it from stdout.
        if let Some(p) = parse_output_json_path(&stdout_text) {
            let parsed = PathBuf::from(p);
            if parsed.exists() {
                chosen_json = parsed;
            }
        }
    }
    if !chosen_json.exists() {
        // Retry briefly in case filesystem write is delayed by IO/AV scan.
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(150)).await;
            if json_path.exists() {
                chosen_json = json_path.clone();
                break;
            }
        }
    }
    if !chosen_json.exists() {
        let parent = output_base
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let prefix = output_base
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let mut candidates = Vec::new();
        if let Ok(entries) = fs::read_dir(&parent) {
            for e in entries.flatten() {
                let p = e.path();
                let is_json = p.extension().and_then(|s| s.to_str()) == Some("json");
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
                if is_json && (name.contains(&prefix) || name.contains("whisper")) {
                    candidates.push(p.display().to_string());
                }
            }
        }
        bail!(
            "WHISPER_OUTPUT_MISSING: expected json not found at {} ; stdout_tail={} ; stderr_tail={} ; json_candidates={}",
            json_path.display(),
            tail_lines(&stdout_text, 4),
            tail_lines(&stderr_text, 4),
            if candidates.is_empty() { "none".to_string() } else { candidates.join(",") }
        );
    }
    let content = read_json_text_with_fallback(&chosen_json)
        .map_err(|e| anyhow!("WHISPER_OUTPUT_READ_FAILED: {} ; path={}", e, chosen_json.display()))?;
    let result: WhisperOutput =
        serde_json::from_str(&content).map_err(|e| anyhow!("WHISPER_PARSE_ERROR: {}", e))?;
    let backend = detect_backend_from_logs(&stdout_text, &stderr_text).unwrap_or(Backend::Cpu);

    Ok(TranscribeResult {
        segments: result.transcription,
        backend,
    })
}

fn windows_runtime_hint(code: Option<i32>) -> String {
    #[cfg(windows)]
    {
        match code {
            Some(-1073741515) => {
                " ; hint=missing runtime dll, please install Microsoft Visual C++ Redistributable 2015-2022 (x64)".to_string()
            }
            Some(-1073741819) => {
                " ; hint=runtime crashed (0xC0000005), try updating GPU driver / disable CUDA runtime on this machine / reinstall VC++ Redistributable".to_string()
            }
            _ => " ; hint=if this machine is new, install Microsoft Visual C++ Redistributable 2015-2022 (x64)".to_string(),
        }
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

pub async fn detect_backend(whisper_path: &Path, model_path: &Path) -> Backend {
    let test_wav = match generate_silent_wav(2) {
        Ok(v) => v,
        Err(_) => return Backend::Cpu,
    };
    let output_base = std::env::temp_dir().join(format!("whisper_probe_{}", Uuid::new_v4()));
    let backend = transcribe(
        whisper_path,
        model_path,
        &test_wav,
        &output_base,
        Some(Backend::Cuda),
        None,
    )
    .await
    .map(|r| r.backend)
    .unwrap_or(Backend::Cpu);
    let _ = cleanup_probe_files(&test_wav, &output_base);
    backend
}

fn generate_silent_wav(duration_sec: u32) -> Result<PathBuf> {
    let sample_rate = 16_000u32;
    let channels = 1u16;
    let bits_per_sample = 16u16;
    let bytes_per_sample = (bits_per_sample / 8) as u32;
    let samples = sample_rate * duration_sec;
    let data_size = samples * channels as u32 * bytes_per_sample;

    let path = std::env::temp_dir().join(format!("whisper_probe_{}.wav", Uuid::new_v4()));
    let mut f = fs::File::create(&path)?;

    f.write_all(b"RIFF")?;
    f.write_all(&(36u32 + data_size).to_le_bytes())?;
    f.write_all(b"WAVE")?;
    f.write_all(b"fmt ")?;
    f.write_all(&16u32.to_le_bytes())?;
    f.write_all(&1u16.to_le_bytes())?;
    f.write_all(&channels.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    let byte_rate = sample_rate * channels as u32 * bytes_per_sample;
    f.write_all(&byte_rate.to_le_bytes())?;
    let block_align = channels * (bits_per_sample / 8);
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&bits_per_sample.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_size.to_le_bytes())?;
    f.write_all(&vec![0u8; data_size as usize])?;

    Ok(path)
}

fn cleanup_probe_files(test_wav: &Path, output_base: &Path) -> Result<()> {
    let _ = fs::remove_file(test_wav);
    let _ = fs::remove_file(output_base.with_extension("json"));
    let _ = fs::remove_file(output_base.with_extension("txt"));
    Ok(())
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

fn parse_output_json_path(stdout_text: &str) -> Option<String> {
    let marker = "output_json: saving output to '";
    for line in stdout_text.lines() {
        if let Some(start) = line.find(marker) {
            let rest = &line[start + marker.len()..];
            if let Some(end) = rest.find('\'') {
                let p = rest[..end].trim();
                if p.ends_with(".json") {
                    return Some(p.to_string());
                }
            }
        }
    }
    None
}

fn detect_backend_from_logs(stdout_text: &str, stderr_text: &str) -> Option<Backend> {
    let mut all = String::with_capacity(stdout_text.len() + stderr_text.len() + 2);
    all.push_str(stdout_text);
    all.push('\n');
    all.push_str(stderr_text);
    let lower = all.to_lowercase();

    if lower.contains("using cuda")
        || lower.contains("cuda0 total size")
        || lower.contains("found gpu device")
    {
        return Some(Backend::Cuda);
    }
    if lower.contains("vulkan") {
        return Some(Backend::Vulkan);
    }
    if lower.contains("no gpu found") || lower.contains("cpu total size") || lower.contains("cpu : sse3") {
        return Some(Backend::Cpu);
    }
    None
}

fn read_json_text_with_fallback(path: &Path) -> Result<String> {
    let bytes = fs::read(path)?;

    if let Ok(s) = String::from_utf8(bytes.clone()) {
        return Ok(s);
    }

    // UTF-16 with BOM (some Windows builds/tools may emit this).
    if bytes.len() >= 2 {
        if bytes[0] == 0xFF && bytes[1] == 0xFE {
            let mut u16s = Vec::with_capacity((bytes.len() - 2) / 2);
            for chunk in bytes[2..].chunks_exact(2) {
                u16s.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            if let Ok(s) = String::from_utf16(&u16s) {
                return Ok(s);
            }
        } else if bytes[0] == 0xFE && bytes[1] == 0xFF {
            let mut u16s = Vec::with_capacity((bytes.len() - 2) / 2);
            for chunk in bytes[2..].chunks_exact(2) {
                u16s.push(u16::from_be_bytes([chunk[0], chunk[1]]));
            }
            if let Ok(s) = String::from_utf16(&u16s) {
                return Ok(s);
            }
        }
    }

    // GBK fallback for legacy Windows codepage output.
    let (gbk_text, _, gbk_had_errors) = GBK.decode(&bytes);
    if !gbk_had_errors {
        return Ok(gbk_text.into_owned());
    }

    // Last resort: keep JSON structure and replace invalid bytes in text fields.
    // whisper output can occasionally contain malformed UTF-8 bytes inside "text".
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::read_json_text_with_fallback;
    use std::fs;

    #[test]
    fn read_json_with_invalid_utf8_fallbacks_lossy() {
        // {"transcription":[{"text":"<invalid bytes>"}]}
        let bytes: Vec<u8> = vec![
            0x7B, 0x22, 0x74, 0x72, 0x61, 0x6E, 0x73, 0x63, 0x72, 0x69, 0x70, 0x74, 0x69, 0x6F, 0x6E, 0x22,
            0x3A, 0x5B, 0x7B, 0x22, 0x74, 0x65, 0x78, 0x74, 0x22, 0x3A, 0x22, 0xE6, 0x89, 0x22, 0x7D, 0x5D,
            0x7D,
        ];
        let path = std::env::temp_dir().join("whisper_invalid_utf8_test.json");
        fs::write(&path, &bytes).expect("write temp file");

        let content = read_json_text_with_fallback(&path).expect("decode should succeed");
        let parsed: serde_json::Value = serde_json::from_str(&content).expect("json parse should succeed");
        assert!(parsed.get("transcription").is_some());

        let _ = fs::remove_file(&path);
    }
}

#[cfg(windows)]
fn hide_console_window(cmd: &mut Command) {
    // CREATE_NO_WINDOW
    cmd.creation_flags(0x08000000);
}

#[cfg(not(windows))]
fn hide_console_window(_cmd: &mut Command) {}
