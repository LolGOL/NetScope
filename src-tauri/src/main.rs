#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod incident;
mod ipc;
mod network;
mod vpn;
#[cfg(windows)]
mod windows;

fn main() {
    use tauri::Manager;

    let incidents = incident::Engine::new();
    let network = network::NetworkEngine::start(incidents.clone())
        .expect("failed to start the network sampler");
    let vpn_disabled = std::env::var_os("NETSCOPE_DISABLE_VPN").is_some_and(|value| value == "1");
    tauri::Builder::default()
        .manage(ipc::AppStart(std::time::SystemTime::now()))
        .manage(network)
        .manage(vpn::Engine::start_with_incidents(
            Some(incidents.clone()),
            vpn_disabled,
        ))
        .manage(incidents)
        .setup(|app| {
            app.manage(incident::Store::new(app.path().app_local_data_dir()?));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ipc::get_app_info,
            ipc::get_network_snapshot,
            ipc::get_vpn_snapshot,
            ipc::incident_status,
            ipc::start_incident,
            ipc::stop_incident,
            ipc::list_incidents,
            ipc::get_incident,
            ipc::save_incident,
            ipc::delete_incident,
            ipc::export_incident
        ])
        .build(tauri::generate_context!())
        .expect("failed to build NetScope")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                app.state::<network::NetworkEngine>().stop();
                app.state::<vpn::Engine>().stop();
            }
        });
}
