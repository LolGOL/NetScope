use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) struct AppStart(pub(crate) SystemTime);

#[tauri::command]
pub(crate) fn get_vpn_snapshot(
    engine: tauri::State<'_, crate::vpn::Engine>,
) -> crate::vpn::Snapshot {
    engine.snapshot()
}

#[tauri::command]
pub(crate) fn get_network_snapshot(
    engine: tauri::State<'_, crate::network::NetworkEngine>,
) -> crate::network::NetworkSnapshot {
    engine.snapshot()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppInfo {
    name: String,
    version: String,
    architecture: &'static str,
    os_version: Option<String>,
    started_at_ms: u64,
    backend_status: BackendStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum BackendStatus {
    Ready,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AppInfoError {
    InvalidStartTime,
}

#[tauri::command]
pub(crate) fn get_app_info(
    app: tauri::AppHandle,
    started: tauri::State<'_, AppStart>,
) -> Result<AppInfo, AppInfoError> {
    let package = app.package_info();
    let elapsed = started
        .0
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AppInfoError::InvalidStartTime)?;
    let started_at_ms =
        u64::try_from(elapsed.as_millis()).map_err(|_| AppInfoError::InvalidStartTime)?;

    #[cfg(windows)]
    let os_version = crate::windows::version();
    #[cfg(not(windows))]
    let os_version = None;

    Ok(AppInfo {
        name: package.name.clone(),
        version: package.version.to_string(),
        architecture: std::env::consts::ARCH,
        os_version,
        started_at_ms,
        backend_status: BackendStatus::Ready,
    })
}

use crate::incident::{self, Engine, Export, Format, Incident, Listing, Store};

#[tauri::command]
pub(crate) fn incident_status(engine: tauri::State<'_, Engine>) -> incident::Status {
    engine.status()
}

#[tauri::command]
pub(crate) fn start_incident(
    app: tauri::AppHandle,
    title: String,
    description: String,
    selected_interface: Option<u32>,
) -> Result<String, &'static str> {
    crate::desktop::start_capture(&app, &title, &description, selected_interface)
}

#[tauri::command]
pub(crate) fn stop_incident(
    app: tauri::AppHandle,
    engine: tauri::State<'_, Engine>,
) -> Result<(), &'static str> {
    let result = engine.stop();
    crate::desktop::refresh_tray(&app);
    result
}

#[tauri::command]
pub(crate) async fn list_incidents(
    store: tauri::State<'_, Store>,
) -> Result<Listing, &'static str> {
    store.list()
}

#[tauri::command]
pub(crate) async fn get_incident(
    engine: tauri::State<'_, Engine>,
    store: tauri::State<'_, Store>,
    id: String,
) -> Result<Incident, &'static str> {
    load_incident(&engine, &store, &id)
}

#[tauri::command]
pub(crate) async fn save_incident(
    engine: tauri::State<'_, Engine>,
    store: tauri::State<'_, Store>,
    id: String,
) -> Result<(), &'static str> {
    store.save(engine.get(&id).ok_or("Incident expired from memory.")?)?;
    engine.mark_saved(&id, true);
    Ok(())
}

#[tauri::command]
pub(crate) async fn delete_incident(
    engine: tauri::State<'_, Engine>,
    store: tauri::State<'_, Store>,
    id: String,
) -> Result<(), &'static str> {
    store.delete(&id)?;
    engine.mark_saved(&id, false);
    Ok(())
}

#[tauri::command]
pub(crate) async fn export_incident(
    engine: tauri::State<'_, Engine>,
    store: tauri::State<'_, Store>,
    id: String,
    format: Format,
) -> Result<Export, &'static str> {
    store.export(load_incident(&engine, &store, &id)?, format)
}

fn load_incident(engine: &Engine, store: &Store, id: &str) -> Result<Incident, &'static str> {
    engine.get(id).map_or_else(|| store.load(id), Ok)
}
