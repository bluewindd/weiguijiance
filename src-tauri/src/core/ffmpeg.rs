use anyhow::{anyhow, bail, Result};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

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

    let mut child = Command::new(ffmpeg_path)
        .args([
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
        .stderr(Stdio::piped())
        .spawn()?;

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
        bail!("FFMPEG_EXTRACT_FAILED");
    }
    Ok(())
}
