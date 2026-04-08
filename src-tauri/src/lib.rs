mod commands;
mod core;
mod db;
use env_logger::Target;
use std::fs::{self, OpenOptions};
use std::path::Path;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logger(None);

    tauri::Builder::default()
        .plugin(tauri_plugin_fs::init())
        .setup(|app| {
            let (conn, db_path) = db::init_database()?;
            let db_state = db::DbState::new(conn);
            let (queue_state, queue_rx) = core::task_queue::new_task_queue();
            core::task_queue::start_worker(
                Some(app.handle().clone()),
                db_state.clone(),
                queue_state.clone(),
                queue_rx,
            );
            match core::task_queue::recover_pending_tasks(&db_state, &queue_state) {
                Ok(requeued) => {
                    if requeued > 0 {
                        log::warn!("requeued {} pending tasks after app restart", requeued);
                    }
                }
                Err(e) => log::warn!("recover pending tasks failed: {}", e),
            }
            app.manage(db_state.clone());
            app.manage(queue_state.clone());
            log::info!("database initialized at {}", db_path.display());
            core::edge_agent::maybe_start_background_agent(db_state.clone(), queue_state.clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::detect::pick_media_files,
            commands::detect::inspect_media_paths,
            commands::detect::scan_media_paths,
            commands::detect::submit_tasks,
            commands::detect::get_tasks,
            commands::detect::cancel_task,
            commands::detect::retry_task,
            commands::detect::get_violations,
            commands::detect::get_transcripts,
            commands::detect::archive_tasks,
            commands::detect::archive_completed_tasks,
            commands::detect::restore_archived_tasks,
            commands::detect::get_perf_metrics,
            commands::detect::refresh_word_library,
            commands::settings::get_app_settings,
            commands::settings::save_app_settings,
            commands::system_check::run_system_check,
            commands::update::check_shared_update,
            commands::update::install_shared_update,
            commands::export::pick_export_dir,
            commands::export::export_excel
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

pub fn run_edge_agent_headless() {
    init_logger(core::edge_agent::edge_agent_log_path().ok());
    match core::edge_agent::run_headless_agent() {
        Ok(()) => {}
        Err(err) => {
            log::error!("edge agent exited with error: {}", err);
        }
    }
}

pub fn run_edge_agent_print_paths() {
    init_logger(core::edge_agent::edge_agent_log_path().ok());
    match core::edge_agent::edge_agent_runtime_paths() {
        Ok(paths) => {
            log::info!("edge agent app_data_dir: {}", paths.app_data_dir.display());
            log::info!("edge agent config_path: {}", paths.config_path.display());
            log::info!("edge agent state_path: {}", paths.state_path.display());
            log::info!("edge agent log_path: {}", paths.log_path.display());
            log::info!(
                "edge agent self_check_report_path: {}",
                paths.self_check_report_path.display()
            );
        }
        Err(err) => log::error!("edge agent print paths failed: {}", err),
    }
}

pub fn run_edge_agent_self_check() {
    init_logger(core::edge_agent::edge_agent_log_path().ok());
    match core::edge_agent::run_headless_agent_self_check() {
        Ok(path) => log::info!("edge agent self-check report written: {}", path.display()),
        Err(err) => log::error!("edge agent self-check failed: {}", err),
    }
}

fn init_logger(log_path: Option<std::path::PathBuf>) {
    let mut builder = env_logger::Builder::new();
    builder.is_test(false);
    builder.format_timestamp_secs();
    if let Some(path) = log_path {
        if let Some(file) = open_log_file(&path) {
            builder.target(Target::Pipe(Box::new(file)));
        }
    }

    if let Ok(filters) = std::env::var("RUST_LOG") {
        builder.parse_filters(&filters);
    } else {
        builder.filter_level(log::LevelFilter::Info);
    }

    let _ = builder.try_init();
}

fn open_log_file(path: &Path) -> Option<std::fs::File> {
    if let Some(parent) = path.parent() {
        if fs::create_dir_all(parent).is_err() {
            return None;
        }
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}
