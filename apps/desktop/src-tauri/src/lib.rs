pub mod connection;
pub mod controller;
pub mod protocol;
pub mod serial;
pub mod storage;

use controller::{ConnectionState, Controller};
use protocol::Response;
use serial::PortCandidate;
use storage::Event;
use tauri::{Manager, State};

#[tauri::command]
fn list_ports(controller: State<'_, Controller>) -> Result<Vec<PortCandidate>, String> {
    controller.list_ports()
}

#[tauri::command]
fn connect_port(
    controller: State<'_, Controller>,
    port: Option<String>,
) -> Result<ConnectionState, String> {
    controller.connect(port)
}

#[tauri::command]
fn disconnect_port(controller: State<'_, Controller>) -> Result<ConnectionState, String> {
    controller.manual_disconnect()
}

#[tauri::command]
fn get_status(controller: State<'_, Controller>) -> Result<Response, String> {
    controller.status()
}

#[tauri::command]
fn set_state(controller: State<'_, Controller>, state: bool) -> Result<(), String> {
    controller.set_state(state)
}

#[tauri::command]
fn start_pulse(controller: State<'_, Controller>, ms: u32) -> Result<(), String> {
    controller.pulse(ms)
}

#[tauri::command]
fn set_watchdog(controller: State<'_, Controller>, ms: u32) -> Result<(), String> {
    controller.set_watchdog(ms)
}

#[tauri::command]
fn list_events(controller: State<'_, Controller>, limit: u32) -> Result<Vec<Event>, String> {
    controller
        .storage()
        .list_events(limit)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn list_settings(controller: State<'_, Controller>) -> Result<Vec<(String, String)>, String> {
    controller
        .storage()
        .list_settings()
        .map_err(|error| error.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .setup(|app| {
            app.manage(Controller::initialize(app.handle())?);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_ports,
            connect_port,
            disconnect_port,
            get_status,
            set_state,
            start_pulse,
            set_watchdog,
            list_events,
            list_settings,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests;
