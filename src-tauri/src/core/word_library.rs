use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, path::Path, path::PathBuf};

pub const SHARED_WORD_LIBRARY_PATH: &str = r"\\Lanfeng\拍摄素材\常用软件\violation_words.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordLibrary {
    pub version: String,
    pub updated_by: Option<String>,
    pub words: Vec<String>,
    pub categories: Option<HashMap<String, Vec<String>>>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub sha256: String,
}

pub fn parse_library(content: &str) -> Result<WordLibrary> {
    let mut lib: WordLibrary = serde_json::from_str(content)
        .map_err(|e| anyhow!("WORD_LIB_INVALID: {}", e))?;
    if lib.words.is_empty() {
        bail!("WORD_LIB_INVALID: words must not be empty");
    }
    lib.source = String::new();
    lib.sha256 = calculate_sha256(content.as_bytes());
    Ok(lib)
}

pub fn read_and_validate(path: &Path, source: &str) -> Result<WordLibrary> {
    let content = fs::read_to_string(path)
        .map_err(|e| anyhow!("WORD_LIB_UNAVAILABLE: {} ({})", e, path.display()))?;
    let mut lib = parse_library(&content)?;
    lib.source = source.to_string();
    lib.sha256 = calculate_sha256(content.as_bytes());
    Ok(lib)
}

pub async fn load_word_library() -> Result<WordLibrary> {
    if let Ok(lib) = read_and_validate(Path::new(SHARED_WORD_LIBRARY_PATH), "shared") {
        let _ = save_local_cache(&lib);
        return Ok(lib);
    }

    let cache_path = local_cache_path()?;
    if let Ok(lib) = read_and_validate(&cache_path, "cache") {
        return Ok(lib);
    }

    let default_path = bundled_default_path();
    read_and_validate(&default_path, "default")
}

pub fn local_cache_path() -> Result<PathBuf> {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .map_err(|_| anyhow!("WORD_LIB_UNAVAILABLE: LOCALAPPDATA is not set"))?;
    let dir = base.join("violation-detector");
    fs::create_dir_all(&dir)?;
    Ok(dir.join("word_library_cache.json"))
}

pub fn save_local_cache(lib: &WordLibrary) -> Result<()> {
    let cache_path = local_cache_path()?;
    let mut obj = serde_json::Map::new();
    obj.insert("version".into(), serde_json::Value::String(lib.version.clone()));
    if let Some(v) = &lib.updated_by {
        obj.insert("updated_by".into(), serde_json::Value::String(v.clone()));
    }
    obj.insert(
        "words".into(),
        serde_json::Value::Array(lib.words.iter().cloned().map(serde_json::Value::String).collect()),
    );
    if let Some(categories) = &lib.categories {
        obj.insert("categories".into(), serde_json::to_value(categories)?);
    }
    fs::write(cache_path, serde_json::to_vec_pretty(&serde_json::Value::Object(obj))?)?;
    Ok(())
}

fn bundled_default_path() -> PathBuf {
    let exe_default = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|pp| pp.join("resources").join("violation_words_default.json")));
    if let Some(p) = exe_default {
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("src-tauri")
        .join("resources")
        .join("violation_words_default.json")
}

fn calculate_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_library_loads() {
        let json = r#"{"version":"2026-04-01","words":["违规词1"]}"#;
        let result = parse_library(json);
        assert!(result.is_ok());
        assert_eq!(result.expect("must parse").words.len(), 1);
    }

    #[test]
    fn test_missing_words_field_fails() {
        let json = r#"{"version":"2026-04-01"}"#;
        let result = parse_library(json);
        assert!(result.is_err());
    }

    #[test]
    fn test_empty_words_array_fails() {
        let json = r#"{"version":"2026-04-01","words":[]}"#;
        let result = parse_library(json);
        assert!(result.is_err());
    }
}
