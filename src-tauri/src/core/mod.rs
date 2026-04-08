pub mod edge_agent;
pub mod faster_whisper;
pub mod ffmpeg;
pub mod model_manager;
pub mod t2s;
pub mod task_queue;
pub mod whisper;
pub mod word_library;
pub mod word_matcher;

use std::path::PathBuf;
use std::process::Command;

pub fn resolve_resource_path(file_name: &str) -> PathBuf {
    let exe_path = std::env::current_exe().ok();
    if let Some(exe) = exe_path {
        if let Some(parent) = exe.parent() {
            for candidate in runtime_resource_candidates(parent, file_name) {
                if candidate.exists() {
                    return candidate;
                }
            }
        }
    }
    if let Some(path_lookup) = resolve_from_path(file_name) {
        return path_lookup;
    }
    PathBuf::from("src-tauri").join("resources").join(file_name)
}

fn runtime_resource_candidates(exe_parent: &std::path::Path, file_name: &str) -> Vec<PathBuf> {
    let mut candidates = vec![
        exe_parent.join("resources").join(file_name),
        exe_parent.join(file_name),
    ];

    if let Ok(runtime_root) = std::env::var("VIDEO_GUARD_RUNTIME_ROOT") {
        let root = PathBuf::from(runtime_root);
        candidates.push(root.join(file_name));
        candidates.push(root.join("Library").join("bin").join(file_name));
    }

    candidates.push(
        PathBuf::from(r"C:\VideoGuard")
            .join("runtime")
            .join("video_guard_v3")
            .join("Library")
            .join("bin")
            .join(file_name),
    );
    candidates.push(PathBuf::from(r"C:\VideoGuard").join("bin").join(file_name));
    candidates
}

fn resolve_from_path(file_name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("where.exe");
        cmd.arg(file_name);
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
        if let Ok(output) = cmd.output() {
            if output.status.success() {
                for line in String::from_utf8_lossy(&output.stdout).lines() {
                    let candidate = PathBuf::from(line.trim());
                    if candidate.exists() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = file_name;
    }
    None
}

pub fn has_nvidia_gpu() -> bool {
    #[cfg(windows)]
    {
        // Fast path: nvidia-smi
        let mut cmd = Command::new("nvidia-smi");
        cmd.arg("-L");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        if let Ok(output) = cmd.output() {
            if output.status.success() && !output.stdout.is_empty() {
                return true;
            }
        }

        // Fallback: query video controller names
        let script = "Get-CimInstance Win32_VideoController | Where-Object { $_.Name -match 'NVIDIA' } | Select-Object -First 1 -ExpandProperty Name";
        let mut ps = Command::new("powershell");
        ps.args(["-NoProfile", "-Command", script]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            ps.creation_flags(0x08000000);
        }
        if let Ok(output) = ps.output() {
            if output.status.success() && !output.stdout.is_empty() {
                return true;
            }
        }

        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::runtime_resource_candidates;
    use std::path::{Path, PathBuf};

    #[test]
    fn runtime_candidates_include_videoguard_runtime_bin() {
        let candidates = runtime_resource_candidates(Path::new(r"C:\App\VideoGuard"), "ffmpeg.exe");
        assert!(
            candidates.iter().any(|path| {
                path == &PathBuf::from(r"C:\VideoGuard\runtime\video_guard_v3\Library\bin\ffmpeg.exe")
            }),
            "expected VideoGuard runtime bin fallback candidate",
        );
    }
}
