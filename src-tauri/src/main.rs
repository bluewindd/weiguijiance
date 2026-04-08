// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--edge-agent-print-paths") {
        violation_detector_lib::run_edge_agent_print_paths();
        return;
    }
    if args.iter().any(|arg| arg == "--edge-agent-self-check") {
        violation_detector_lib::run_edge_agent_self_check();
        return;
    }
    if args.iter().any(|arg| arg == "--edge-agent") {
        violation_detector_lib::run_edge_agent_headless();
        return;
    }
    violation_detector_lib::run()
}
