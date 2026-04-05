use anyhow::{anyhow, bail, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy)]
pub enum ErrorCode {
    FfmpegTimeout,
}

pub async fn extract_audio(
    ffmpeg_path: &Path,
    input: &Path,
    output_wav: &Path,
    cancel_token: Option<&CancellationToken>,
) -> Result<()> {
    extract_audio_segment(ffmpeg_path, input, output_wav, None, None, cancel_token).await
}

pub async fn extract_audio_segment(
    ffmpeg_path: &Path,
    input: &Path,
    output_wav: &Path,
    start_ms: Option<i64>,
    duration_ms: Option<i64>,
    cancel_token: Option<&CancellationToken>,
) -> Result<()> {
    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        bail!("TASK_CANCELED");
    }

    let mut args: Vec<String> = Vec::new();
    if let Some(ms) = start_ms.filter(|v| *v > 0) {
        args.push("-ss".into());
        args.push(format_seconds(ms));
    }
    if let Some(ms) = duration_ms.filter(|v| *v > 0) {
        args.push("-t".into());
        args.push(format_seconds(ms));
    }

    args.extend_from_slice(&[
        "-i".into(),
        input.to_string_lossy().to_string(),
        "-ar".into(),
        "16000".into(),
        "-ac".into(),
        "1".into(),
        "-c:a".into(),
        "pcm_s16le".into(),
        "-vn".into(),
        output_wav.to_string_lossy().to_string(),
        "-y".into(),
    ]);

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args(args).stdout(Stdio::null()).stderr(Stdio::piped());
    hide_console_window(&mut cmd);
    let mut child = cmd.spawn()?;

    let mut stderr_pipe = child.stderr.take();
    let status = if let Some(token) = cancel_token {
        tokio::select! {
            _ = token.cancelled() => {
                let _ = child.kill().await;
                bail!("TASK_CANCELED");
            }
            result = tokio::time::timeout(Duration::from_secs(120), child.wait()) => {
                result.map_err(|_| anyhow!("{:?}", ErrorCode::FfmpegTimeout))??
            }
        }
    } else {
        tokio::time::timeout(Duration::from_secs(120), child.wait())
            .await
            .map_err(|_| anyhow!("{:?}", ErrorCode::FfmpegTimeout))??
    };

    if !status.success() {
        let mut stderr_raw = Vec::new();
        if let Some(mut pipe) = stderr_pipe.take() {
            let _ = pipe.read_to_end(&mut stderr_raw).await;
        }
        let stderr = String::from_utf8_lossy(&stderr_raw);
        let tail = stderr
            .lines()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        bail!("FFMPEG_EXTRACT_FAILED: {}", tail);
    }
    if !output_wav.exists() {
        bail!(
            "FFMPEG_OUTPUT_MISSING: expected wav not found at {}",
            output_wav.display()
        );
    }
    Ok(())
}

pub async fn probe_media_duration_ms(ffmpeg_path: &Path, input: &Path) -> Result<i64> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-i",
        &input.to_string_lossy(),
        "-f",
        "null",
        "-",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    hide_console_window(&mut cmd);
    let output = tokio::time::timeout(Duration::from_secs(20), cmd.output())
        .await
        .map_err(|_| anyhow!("{:?}", ErrorCode::FfmpegTimeout))??;

    let stderr = String::from_utf8_lossy(&output.stderr);
    parse_duration_ms(&stderr).ok_or_else(|| anyhow!("FFMPEG_DURATION_PARSE_FAILED"))
}

fn parse_duration_ms(stderr: &str) -> Option<i64> {
    let line = stderr.lines().find(|l| l.contains("Duration:"))?;
    let start = line.find("Duration:")? + "Duration:".len();
    let rest = &line[start..];
    let token = rest
        .split(',')
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let mut parts = token.split(':');
    let hh = parts.next()?.parse::<i64>().ok()?;
    let mm = parts.next()?.parse::<i64>().ok()?;
    let sec_ms = parts.next()?;
    let mut sec_parts = sec_ms.split('.');
    let ss = sec_parts.next()?.parse::<i64>().ok()?;
    let ms = sec_parts
        .next()
        .map(|v| {
            let padded = format!("{:0<3}", v);
            padded.chars().take(3).collect::<String>()
        })
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    Some(hh * 3_600_000 + mm * 60_000 + ss * 1_000 + ms)
}

fn format_seconds(ms: i64) -> String {
    let ms = ms.max(0);
    format!("{:.3}", ms as f64 / 1000.0)
}

#[cfg(windows)]
fn hide_console_window(cmd: &mut Command) {
    // CREATE_NO_WINDOW
    cmd.creation_flags(0x08000000);
}

#[cfg(not(windows))]
fn hide_console_window(_cmd: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::parse_duration_ms;

    #[test]
    fn parse_duration_works() {
        let input = "  Duration: 00:12:34.56, start: 0.000000, bitrate: 192 kb/s";
        assert_eq!(parse_duration_ms(input), Some(754_560));
    }
}
