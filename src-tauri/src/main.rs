#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod desktop;
#[cfg(windows)]
mod desktop_autostart;
#[cfg(windows)]
mod desktop_native;
#[cfg(windows)]
mod desktop_placement;
mod incident;
mod ipc;
mod monitoring;
mod network;
mod radar_ipc;
mod vpn;
#[cfg(windows)]
mod windows;

fn main() {
    use tauri::Manager;

    let builder = tauri::Builder::default();
    #[cfg(windows)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
        if !args
            .iter()
            .skip(1)
            .any(|arg| arg == desktop_autostart::ARGUMENT)
        {
            desktop::open(app, None);
        }
    }));

    builder
        .manage(ipc::AppStart(std::time::SystemTime::now()))
        .setup(|app| {
            let directory = match std::env::var_os("NETSCOPE_DATA_DIR") {
                Some(path) => {
                    let path = std::path::PathBuf::from(path);
                    if !path.is_absolute() {
                        return Err("NETSCOPE_DATA_DIR must be an absolute path.".into());
                    }
                    path
                }
                None => app.path().app_local_data_dir()?,
            };
            let monitoring = monitoring::new();
            let radar = radar_ipc::Service::start(&directory, &monitoring);
            let incidents = incident::Engine::new(Some(radar.radar.clone()));
            app.manage(radar);
            let vpn_disabled =
                std::env::var_os("NETSCOPE_DISABLE_VPN").is_some_and(|value| value == "1");
            app.manage(network::NetworkEngine::start(
                incidents.clone(),
                monitoring.clone(),
            )?);
            app.manage(vpn::Engine::start_with_incidents(
                Some(incidents.clone()),
                vpn_disabled,
                monitoring.clone(),
            ));
            app.manage(monitoring);
            app.manage(incidents);
            app.manage(incident::Store::new(directory.clone()));
            desktop::setup(app, directory)
        })
        .on_window_event(desktop::window_event)
        .invoke_handler(tauri::generate_handler![
            ipc::get_app_info,
            ipc::get_network_snapshot,
            ipc::get_vpn_snapshot,
            desktop::get_desktop_state,
            desktop::get_desktop_preferences,
            desktop::set_desktop_preferences,
            desktop::set_windows_autostart,
            desktop::set_monitoring_paused,
            ipc::incident_status,
            ipc::start_incident,
            ipc::stop_incident,
            ipc::list_incidents,
            ipc::get_incident,
            ipc::save_incident,
            ipc::delete_incident,
            radar_ipc::get_radar_dashboard,
            radar_ipc::set_radar_preferences,
            radar_ipc::refresh_radar,
            radar_ipc::detect_radar_network,
            ipc::export_incident
        ])
        .build(tauri::generate_context!())
        .expect("failed to build NetScope")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                if let Some(control) = app.try_state::<monitoring::Control>() {
                    monitoring::shutdown(&control);
                }
                if let Some(network) = app.try_state::<network::NetworkEngine>() {
                    network.stop();
                }
                if let Some(vpn) = app.try_state::<vpn::Engine>() {
                    vpn.stop();
                }
            }
        });
}
