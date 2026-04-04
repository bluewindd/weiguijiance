use crate::core::resolve_resource_path;
use anyhow::{anyhow, bail, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

pub async fn ensure_model(model: &str) -> Result<PathBuf> {
    let model_name = normalized_model_name(model);
    let file_name = model_file_name(model_name);
    let local_path = local_model_path(file_name)?;
    let expected_sha = load_expected_sha(file_name)?;

    let skip_sha = is_placeholder_sha(&expected_sha);
    if local_path.exists() && (skip_sha || sha256_matches(&local_path, &expected_sha)?) {
        return Ok(local_path);
    }

    let shared_path = PathBuf::from(format!(
        r"\\Lanfeng\拍摄素材\常用软件\models\{}",
        file_name
    ));
    if shared_path.exists() {
        ensure_parent(&local_path)?;
        if fs::copy(&shared_path, &local_path).is_ok() {
            if skip_sha || sha256_matches(&local_path, &expected_sha)? {
                return Ok(local_path);
            }
            let _ = fs::remove_file(&local_path);
        }
    }

    let bundled_path = resolve_resource_path(&format!("models/{}", file_name));
    if bundled_path.exists() && (skip_sha || sha256_matches(&bundled_path, &expected_sha)?) {
        ensure_parent(&local_path)?;
        fs::copy(&bundled_path, &local_path)?;
        return Ok(local_path);
    }

    let url = model_download_url(file_name);
    bail!(
        "MODEL_NOT_FOUND: {} not available from local/shared/bundled sources. Download URL: {} ; place file to {}",
        file_name,
        url,
        local_path.display()
    )
}

pub fn model_file_name(model: &str) -> &'static str {
    if model == "large-v3-turbo" {
        "ggml-large-v3-turbo.bin"
    } else {
        "ggml-small.bin"
    }
}

pub fn normalized_model_name(model: &str) -> &str {
    model
        .split_once(':')
        .map(|(left, _)| left)
        .unwrap_or(model)
}

fn model_download_url(file_name: &str) -> &'static str {
    match file_name {
        "ggml-large-v3-turbo.bin" => {
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin"
        }
        _ => "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
    }
}

fn is_placeholder_sha(v: &str) -> bool {
    let t = v.trim().to_lowercase();
    t.is_empty() || t.contains("占位") || t == "placeholder" || t.len() != 64 || !t.chars().all(|c| c.is_ascii_hexdigit())
}

fn local_model_path(file_name: &str) -> Result<PathBuf> {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .map_err(|_| anyhow!("MODEL_NOT_FOUND: LOCALAPPDATA is not set"))?;
    Ok(base.join("violation-detector").join("models").join(file_name))
}

fn load_expected_sha(file_name: &str) -> Result<String> {
    let path = resolve_resource_path("model_sha256.json");
    let content = fs::read_to_string(&path)
        .map_err(|e| anyhow!("MODEL_NOT_FOUND: cannot read model_sha256.json: {}", e))?;
    let map: HashMap<String, String> = serde_json::from_str(&content)
        .map_err(|e| anyhow!("MODEL_NOT_FOUND: invalid model_sha256.json: {}", e))?;
    map.get(file_name)
        .cloned()
        .ok_or_else(|| anyhow!("MODEL_NOT_FOUND: expected sha not found for {}", file_name))
}

fn sha256_matches(path: &Path, expected: &str) -> Result<bool> {
    let actual = calculate_sha256(path)?;
    Ok(actual.eq_ignore_ascii_case(expected))
}

fn calculate_sha256(path: &Path) -> Result<String> {
    let file = fs::File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}
