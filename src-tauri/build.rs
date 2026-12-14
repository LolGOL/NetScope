fn main() {
    println!("cargo:rerun-if-changed=windows-app.manifest");
    let windows =
        tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows-app.manifest"));
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .windows_attributes(windows)
            .app_manifest(tauri_build::AppManifest::new().commands(&[
                "get_app_info",
                "get_network_snapshot",
                "get_vpn_snapshot",
                "get_desktop_state",
                "get_desktop_preferences",
                "set_desktop_preferences",
                "set_windows_autostart",
                "set_monitoring_paused",
                "incident_status",
                "start_incident",
                "stop_incident",
                "list_incidents",
                "get_incident",
                "save_incident",
                "delete_incident",
                "export_incident",
                "get_radar_dashboard",
                "set_radar_preferences",
                "refresh_radar",
                "detect_radar_network",
            ])),
    )
    .expect("failed to configure the Tauri application");
}
