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
        let candidate = exe
            .parent()
            .map(|p| p.join("resources").join(file_name))
            .unwrap_or_else(|| PathBuf::from(file_name));
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from("src-tauri").join("resources").join(file_name)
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
