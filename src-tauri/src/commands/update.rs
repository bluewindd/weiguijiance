use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::AppHandle;

const SHARED_UPDATE_MANIFEST: &str = r"\\Lanfeng\拍摄素材\常用软件\violation_detector_update.json";

#[derive(Debug, Deserialize)]
struct SharedUpdateManifest {
    version: String,
    installer: String,
    notes: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedUpdateInfo {
    pub has_update: bool,
    pub current_version: String,
    pub target_version: Option<String>,
    pub installer_path: Option<String>,
    pub notes: Option<String>,
    pub manifest_path: String,
}

#[tauri::command]
pub async fn check_shared_update(app: AppHandle) -> Result<SharedUpdateInfo, String> {
    let current_version = app.package_info().version.to_string();
    let manifest_path = PathBuf::from(SHARED_UPDATE_MANIFEST);
    if !manifest_path.exists() {
        return Ok(SharedUpdateInfo {
            has_update: false,
            current_version,
            target_version: None,
            installer_path: None,
            notes: None,
            manifest_path: manifest_path.display().to_string(),
        });
    }

    let text = fs::read_to_string(&manifest_path).map_err(|e| format!("UPDATE_CHECK_FAILED: {}", e))?;
    let manifest: SharedUpdateManifest =
        serde_json::from_str(&text).map_err(|e| format!("UPDATE_MANIFEST_INVALID: {}", e))?;
    let installer_path = PathBuf::from(&manifest.installer);
    let version_newer = compare_versions(&manifest.version, &current_version) > 0;
    let installer_ready = installer_path.exists();
    let has_update = version_newer && installer_ready;
    let notes = if version_newer && !installer_ready {
        Some(format!(
            "发现新版本 {}，但安装包不存在：{}",
            manifest.version,
            installer_path.display()
        ))
    } else {
        manifest.notes
    };

    Ok(SharedUpdateInfo {
        has_update,
        current_version,
        target_version: Some(manifest.version),
        installer_path: if installer_ready {
            Some(manifest.installer)
        } else {
            None
        },
        notes,
        manifest_path: manifest_path.display().to_string(),
    })
}

#[tauri::command]
pub async fn install_shared_update(app: AppHandle, installer_path: String) -> Result<(), String> {
    let src = PathBuf::from(&installer_path);
    if !src.exists() {
        return Err(format!("UPDATE_INSTALLER_MISSING: {}", src.display()));
    }
    if src
        .extension()
        .and_then(|s| s.to_str())
        .map(|ext| !ext.eq_ignore_ascii_case("exe"))
        .unwrap_or(true)
    {
        return Err("UPDATE_INSTALLER_INVALID: only .exe installer is supported".into());
    }

    let dst_dir = local_update_dir().map_err(|e| e.to_string())?;
    fs::create_dir_all(&dst_dir).map_err(|e| format!("UPDATE_COPY_FAILED: {}", e))?;
    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("violation-detector-update.exe");
    let dst = dst_dir.join(file_name);
    fs::copy(&src, &dst).map_err(|e| format!("UPDATE_COPY_FAILED: {}", e))?;

    let mut cmd = std::process::Command::new(&dst);
    cmd.arg("/S");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn()
        .map_err(|e| format!("UPDATE_INSTALL_LAUNCH_FAILED: {}", e))?;

    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(900)).await;
        app.exit(0);
    });
    Ok(())
}

fn local_update_dir() -> Result<PathBuf> {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    Ok(base.join("violation-detector").join("updates"))
}

fn compare_versions(a: &str, b: &str) -> i32 {
    let pa = parse_version_parts(a);
    let pb = parse_version_parts(b);
    for i in 0..pa.len().max(pb.len()) {
        let va = *pa.get(i).unwrap_or(&0);
        let vb = *pb.get(i).unwrap_or(&0);
        if va > vb {
            return 1;
        }
        if va < vb {
            return -1;
        }
    }
    0
}

fn parse_version_parts(v: &str) -> Vec<i64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<i64>().unwrap_or(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::compare_versions;

    #[test]
    fn test_compare_versions() {
        assert_eq!(compare_versions("1.2.0", "1.1.9"), 1);
        assert_eq!(compare_versions("1.2.0", "1.2.0"), 0);
        assert_eq!(compare_versions("1.0.9", "1.1.0"), -1);
    }
}
