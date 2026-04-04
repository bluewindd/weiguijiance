use anyhow::{anyhow, bail, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use tokio::io::AsyncReadExt;

#[derive(Debug, Clone, Copy)]
pub enum ErrorCode {
    FfmpegTimeout,
    FfmpegExtractFailed,
}

pub async fn extract_audio(
    ffmpeg_path: &Path,
    input: &Path,
    output_wav: &Path,
    cancel_token: Option<&CancellationToken>,
) -> Result<()> {
    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        bail!("TASK_CANCELED");
    }

    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-i",
        &input.to_string_lossy(),
        "-ar",
        "16000",
        "-ac",
        "1",
        "-c:a",
        "pcm_s16le",
        "-vn",
        &output_wav.to_string_lossy(),
        "-y",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    hide_console_window(&mut cmd);
    let mut child = cmd.spawn()?;

    let mut stderr_pipe = child.stderr.take();
    let status = if let Some(token) = cancel_token {
        tokio::select! {
            _ = token.cancelled() => {
                let _ = child.kill().await;
                bail!("TASK_CANCELED");
            }
            result = tokio::time::timeout(Duration::from_secs(60), child.wait()) => {
                result.map_err(|_| anyhow!("{:?}", ErrorCode::FfmpegTimeout))??
            }
        }
    } else {
        tokio::time::timeout(Duration::from_secs(60), child.wait())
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
            .take(3)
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

#[cfg(windows)]
fn hide_console_window(cmd: &mut Command) {
    // CREATE_NO_WINDOW
    cmd.creation_flags(0x08000000);
}

#[cfg(not(windows))]
fn hide_console_window(_cmd: &mut Command) {}
