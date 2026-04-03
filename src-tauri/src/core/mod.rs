pub mod ffmpeg;
pub mod model_manager;
pub mod task_queue;
pub mod t2s;
pub mod whisper;
pub mod word_library;
pub mod word_matcher;

use std::path::PathBuf;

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
