mod commands;
mod core;
mod db;
use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = env_logger::builder().is_test(false).try_init();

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
    let _ = env_logger::builder().is_test(false).try_init();
    match core::edge_agent::run_headless_agent() {
        Ok(()) => {}
        Err(err) => {
            log::error!("edge agent exited with error: {}", err);
        }
    }
}
