// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|arg| arg == "--edge-agent") {
        violation_detector_lib::run_edge_agent_headless();
        return;
    }
    violation_detector_lib::run()
}
