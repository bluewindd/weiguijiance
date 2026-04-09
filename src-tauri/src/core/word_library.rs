use anyhow::{anyhow, bail, Result};
use lazy_static::lazy_static;
use reqwest::header::{HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use std::{collections::{HashMap, HashSet}, fs, path::Path, path::PathBuf};

pub const SHARED_WORD_LIBRARY_PATH: &str = r"\\Lanfeng\拍摄素材\常用软件\violation_words.json";
const WORD_LIBRARY_CACHE_TTL_SECS: u64 = 120;

lazy_static! {
    static ref WORD_LIBRARY_CACHE: Mutex<Option<WordLibraryCacheEntry>> = Mutex::new(None);
}

#[derive(Debug, Clone)]
struct WordLibraryCacheEntry {
    loaded_at: Instant,
    lib: WordLibrary,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WordLibrary {
    pub version: String,
    pub updated_by: Option<String>,
    pub words: Vec<String>,
    pub categories: Option<HashMap<String, Vec<String>>>,
    #[serde(default)]
    pub word_meta: HashMap<String, WordMeta>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WordMeta {
    pub category: Option<String>,
    pub severity: Option<i64>,
}

pub fn parse_library(content: &str) -> Result<WordLibrary> {
    let value: serde_json::Value =
        serde_json::from_str(content).map_err(|e| anyhow!("WORD_LIB_INVALID: {}", e))?;
    let obj = value
        .as_object()
        .ok_or_else(|| anyhow!("WORD_LIB_INVALID: top-level JSON must be object"))?;

    let version = parse_version(obj.get("version"))?;
    let updated_by = obj
        .get("updated_by")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let (words, categories_from_words, mut word_meta) = parse_words(obj.get("words"))?;
    if words.is_empty() {
        bail!("WORD_LIB_INVALID: words must not be empty");
    }

    let extra_word_meta = parse_word_meta(obj.get("word_meta"))?;
    for (word, meta) in extra_word_meta {
        merge_word_meta_entry(&mut word_meta, word, meta);
    }

    let mut categories = parse_categories(obj.get("categories"))?;
    if let Some(from_words) = categories_from_words {
        for (cat, cat_words) in from_words {
            categories.entry(cat).or_default().extend(cat_words);
        }
    }

    let categories = if categories.is_empty() {
        None
    } else {
        Some(dedup_categories(categories))
    };

    let lib = WordLibrary {
        version,
        updated_by,
        words,
        categories,
        word_meta,
        source: String::new(),
        sha256: calculate_sha256(content.as_bytes()),
    };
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
    if let Ok(lib) = load_from_center().await {
        let _ = save_local_cache(&lib);
        return Ok(lib);
    }

    let cache_path = local_cache_path()?;
    if let Ok(lib) = read_and_validate(&cache_path, "cache") {
        return Ok(lib);
    }

    if let Ok(lib) = read_and_validate(Path::new(SHARED_WORD_LIBRARY_PATH), "shared") {
        let _ = save_local_cache(&lib);
        return Ok(lib);
    }

    let default_path = bundled_default_path();
    read_and_validate(&default_path, "default")
}

#[derive(Debug, Clone, Deserialize, Default)]
struct CenterWordlistConfig {
    center_api_base: Option<String>,
    api_key: Option<String>,
}

async fn load_from_center() -> Result<WordLibrary> {
    let config = load_center_config()?;
    let base = config
        .center_api_base
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_string();
    if base.is_empty() {
        bail!("WORD_LIB_CENTER_UNAVAILABLE: center_api_base missing");
    }

    let mut headers = HeaderMap::new();
    if let Some(api_key) = config.api_key.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        headers.insert(
            "X-API-Key",
            HeaderValue::from_str(api_key).map_err(|e| anyhow!("WORD_LIB_CENTER_UNAVAILABLE: invalid api key: {}", e))?,
        );
    }

    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()?
        .get(format!("{}/api/edge/wordlist", base))
        .headers(headers)
        .send()
        .await
        .map_err(|e| anyhow!("WORD_LIB_CENTER_UNAVAILABLE: {}", e))?;

    if !response.status().is_success() {
        bail!("WORD_LIB_CENTER_UNAVAILABLE: http {}", response.status());
    }

    let payload: serde_json::Value = response.json().await?;
    let words = payload
        .get("words")
        .and_then(|v| v.as_array())
        .cloned()
        .ok_or_else(|| anyhow!("WORD_LIB_CENTER_UNAVAILABLE: invalid words payload"))?;
    let version = payload
        .get("version")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow!("WORD_LIB_CENTER_UNAVAILABLE: missing version"))?;

    let normalized = serde_json::json!({
        "version": version,
        "updated_by": "center-api",
        "words": words,
    });
    let mut lib = parse_library(&normalized.to_string())?;
    lib.source = "center".to_string();
    lib.sha256 = calculate_sha256(normalized.to_string().as_bytes());
    Ok(lib)
}

fn load_center_config() -> Result<CenterWordlistConfig> {
    let config_path = crate::db::app_data_dir()?.join("edge_agent.json");
    let content = fs::read_to_string(&config_path)
        .map_err(|e| anyhow!("WORD_LIB_CENTER_UNAVAILABLE: {} ({})", e, config_path.display()))?;
    serde_json::from_str::<CenterWordlistConfig>(&content)
        .map_err(|e| anyhow!("WORD_LIB_CENTER_UNAVAILABLE: invalid config: {}", e))
}

pub async fn load_word_library_cached(force_refresh: bool) -> Result<WordLibrary> {
    if !force_refresh {
        if let Some(cached) = WORD_LIBRARY_CACHE
            .lock()
            .expect("word lib cache lock poisoned")
            .clone()
        {
            if cached.loaded_at.elapsed() < Duration::from_secs(WORD_LIBRARY_CACHE_TTL_SECS) {
                return Ok(cached.lib);
            }
        }
    }

    let lib = load_word_library().await?;
    *WORD_LIBRARY_CACHE
        .lock()
        .expect("word lib cache lock poisoned") = Some(WordLibraryCacheEntry {
        loaded_at: Instant::now(),
        lib: lib.clone(),
    });
    Ok(lib)
}

pub fn invalidate_word_library_cache() {
    *WORD_LIBRARY_CACHE
        .lock()
        .expect("word lib cache lock poisoned") = None;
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
    if !lib.word_meta.is_empty() {
        obj.insert("word_meta".into(), serde_json::to_value(&lib.word_meta)?);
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

fn parse_version(value: Option<&serde_json::Value>) -> Result<String> {
    let Some(v) = value else {
        bail!("WORD_LIB_INVALID: version is required");
    };
    if let Some(s) = v.as_str() {
        return Ok(s.to_string());
    }
    if let Some(n) = v.as_i64() {
        return Ok(n.to_string());
    }
    if let Some(n) = v.as_u64() {
        return Ok(n.to_string());
    }
    if let Some(f) = v.as_f64() {
        return Ok(f.to_string());
    }
    bail!("WORD_LIB_INVALID: version must be string/number")
}

fn parse_words(
    words_value: Option<&serde_json::Value>,
) -> Result<(Vec<String>, Option<HashMap<String, Vec<String>>>, HashMap<String, WordMeta>)> {
    let Some(words_value) = words_value else {
        bail!("WORD_LIB_INVALID: words is required");
    };
    let arr = words_value
        .as_array()
        .ok_or_else(|| anyhow!("WORD_LIB_INVALID: words must be array"))?;

    let mut words = Vec::new();
    let mut seen = HashSet::new();
    let mut categories: HashMap<String, Vec<String>> = HashMap::new();
    let mut word_meta: HashMap<String, WordMeta> = HashMap::new();

    for item in arr {
        match item {
            serde_json::Value::String(s) => {
                let w = s.trim();
                if w.is_empty() {
                    continue;
                }
                if seen.insert(w.to_string()) {
                    words.push(w.to_string());
                }
            }
            serde_json::Value::Object(map) => {
                let enabled = map.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                if !enabled {
                    continue;
                }
                let Some(word_str) = map.get("word").and_then(|v| v.as_str()) else {
                    continue;
                };
                let w = word_str.trim();
                if w.is_empty() {
                    continue;
                }
                if seen.insert(w.to_string()) {
                    words.push(w.to_string());
                }
                let mut meta = WordMeta::default();
                if let Some(cat) = map.get("category").and_then(|v| v.as_str()) {
                    let cat = cat.trim().to_string();
                    if !cat.is_empty() {
                        categories.entry(cat.clone()).or_default().push(w.to_string());
                        meta.category = Some(cat);
                    }
                }
                if let Some(severity) = parse_severity_value(map.get("severity")) {
                    meta.severity = Some(severity);
                }
                if meta.category.is_some() || meta.severity.is_some() {
                    merge_word_meta_entry(&mut word_meta, w.to_string(), meta);
                }
            }
            _ => {}
        }
    }

    let categories_opt = if categories.is_empty() {
        None
    } else {
        Some(dedup_categories(categories))
    };
    Ok((words, categories_opt, word_meta))
}

fn parse_categories(value: Option<&serde_json::Value>) -> Result<HashMap<String, Vec<String>>> {
    let Some(value) = value else {
        return Ok(HashMap::new());
    };
    let obj = value
        .as_object()
        .ok_or_else(|| anyhow!("WORD_LIB_INVALID: categories must be object"))?;
    let mut out = HashMap::new();
    for (k, v) in obj {
        let arr = v
            .as_array()
            .ok_or_else(|| anyhow!("WORD_LIB_INVALID: categories[{}] must be array", k))?;
        let mut words = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                let w = s.trim();
                if !w.is_empty() {
                    words.push(w.to_string());
                }
            }
        }
        if !words.is_empty() {
            out.insert(k.clone(), words);
        }
    }
    Ok(out)
}

fn dedup_categories(mut categories: HashMap<String, Vec<String>>) -> HashMap<String, Vec<String>> {
    for words in categories.values_mut() {
        let mut seen = HashSet::new();
        words.retain(|w| seen.insert(w.clone()));
    }
    categories
}

fn parse_word_meta(value: Option<&serde_json::Value>) -> Result<HashMap<String, WordMeta>> {
    let Some(value) = value else {
        return Ok(HashMap::new());
    };
    let obj = value
        .as_object()
        .ok_or_else(|| anyhow!("WORD_LIB_INVALID: word_meta must be object"))?;
    let mut out = HashMap::new();
    for (word, raw_meta) in obj {
        let mut meta = WordMeta::default();
        if let Some(meta_obj) = raw_meta.as_object() {
            if let Some(cat) = meta_obj.get("category").and_then(|v| v.as_str()) {
                let trimmed = cat.trim();
                if !trimmed.is_empty() {
                    meta.category = Some(trimmed.to_string());
                }
            }
            if let Some(severity) = parse_severity_value(meta_obj.get("severity")) {
                meta.severity = Some(severity);
            }
        }
        if meta.category.is_some() || meta.severity.is_some() {
            merge_word_meta_entry(&mut out, word.to_string(), meta);
        }
    }
    Ok(out)
}

fn parse_severity_value(value: Option<&serde_json::Value>) -> Option<i64> {
    let raw = value?;
    let parsed = if let Some(v) = raw.as_i64() {
        Some(v)
    } else if let Some(v) = raw.as_u64() {
        i64::try_from(v).ok()
    } else if let Some(v) = raw.as_str() {
        v.trim().parse::<i64>().ok()
    } else {
        None
    }?;
    Some(parsed.clamp(1, 5))
}

fn merge_word_meta_entry(map: &mut HashMap<String, WordMeta>, word: String, incoming: WordMeta) {
    match map.get_mut(&word) {
        Some(existing) => {
            if existing.category.is_none() {
                existing.category = incoming.category;
            }
            existing.severity = match (existing.severity, incoming.severity) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (None, Some(b)) => Some(b),
                (Some(a), None) => Some(a),
                (None, None) => None,
            };
        }
        None => {
            map.insert(word, incoming);
        }
    }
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

    #[test]
    fn test_object_words_format_loads() {
        let json = r#"{
          "version": 1,
          "words": [
            {"word":"违禁A","category":"极限词","enabled":true},
            {"word":"违禁B","category":"敏感词","enabled":false},
            {"word":"违禁C","category":"极限词"}
          ]
        }"#;
        let result = parse_library(json).expect("must parse");
        assert_eq!(result.version, "1");
        assert_eq!(result.words, vec!["违禁A".to_string(), "违禁C".to_string()]);
        assert!(result.categories.is_some());
        let cats = result.categories.unwrap();
        assert_eq!(cats.get("极限词").map(|x| x.len()), Some(2));
    }
}
