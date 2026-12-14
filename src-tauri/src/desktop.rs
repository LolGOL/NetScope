#[cfg(windows)]
use crate::desktop_native as native;
#[cfg(windows)]
use crate::{desktop_autostart as autostart, desktop_placement as placement};
use crate::{incident, monitoring};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Emitter, Manager, Window, WindowEvent};

const STATE_EVENT: &str = "desktop-state";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Preferences {
    minimize_to_tray: bool,
    close_to_tray: bool,
    start_in_tray: bool,
    hotkey_enabled: bool,
    hotkey: String,
    notifications: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            minimize_to_tray: false,
            close_to_tray: false,
            start_in_tray: false,
            hotkey_enabled: false,
            hotkey: "Ctrl+Alt+F9".into(),
            notifications: false,
        }
    }
}

impl Preferences {
    fn read(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        write_json(path, self)
    }
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    fs::create_dir_all(path.parent().expect("desktop data directory"))?;
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = File::create(&temporary)?;
        file.write_all(&serde_json::to_vec(value)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopPreferences {
    preferences: Preferences,
    tray_available: bool,
    native_available: bool,
    hotkey_error: Option<&'static str>,
    #[cfg(windows)]
    autostart: autostart::Status,
    #[cfg(not(windows))]
    autostart: &'static str,
}

#[derive(Clone, Copy, Serialize)]
pub(crate) enum Destination {
    Incidents,
    Settings,
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct DesktopState {
    active: bool,
    destination: Option<Destination>,
    revision: u32,
    navigation: u32,
    paused: bool,
    recording: bool,
}

struct Tray {
    icon: TrayIcon,
    capture: MenuItem<tauri::Wry>,
    monitoring: MenuItem<tauri::Wry>,
}

struct NativePreferences {
    preferences: Preferences,
    #[cfg(windows)]
    registered: Option<native::Hotkey>,
    hotkey_error: Option<&'static str>,
}

struct Desktop {
    path: PathBuf,
    #[cfg(windows)]
    placement_path: PathBuf,
    restore_maximized: AtomicBool,
    preferences: Mutex<NativePreferences>,
    native_available: bool,
    state: Mutex<DesktopState>,
    tray: Option<Tray>,
    exiting: AtomicBool,
    capture_started: tokio::sync::Notify,
}

impl Desktop {
    fn tray_available(&self) -> bool {
        #[cfg(windows)]
        if !native::taskbar_available() {
            return false;
        }
        self.tray.is_some()
    }
}

pub(crate) fn setup(app: &App, directory: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let path = directory.join("desktop.json");
    let tray = build_tray(app).map_err(|error| eprintln!("NetScope tray unavailable: {error}"));
    #[cfg(windows)]
    let native_available = native::attach(app.handle());
    #[cfg(not(windows))]
    let native_available = false;
    let mut preferences = NativePreferences {
        preferences: Preferences::read(&path),
        #[cfg(windows)]
        registered: None,
        hotkey_error: None,
    };
    if preferences.preferences.hotkey_enabled {
        #[cfg(windows)]
        if native_available {
            match native::Hotkey::parse(&preferences.preferences.hotkey)
                .and_then(|key| key.register(app.handle()).map(|()| key))
            {
                Ok(key) => preferences.registered = Some(key),
                Err(error) => preferences.hotkey_error = Some(error),
            }
        }
    }
    #[cfg(windows)]
    let (placement_path, restore_maximized, start_hidden) = {
        let placement_path = directory.join("window.json");
        let window = app
            .get_webview_window("main")
            .ok_or("Missing main window")?;
        let maximized = placement::restore(&window, &placement_path);
        let start_hidden = preferences.preferences.start_in_tray
            && std::env::args_os()
                .skip(1)
                .any(|arg| arg == autostart::ARGUMENT)
            && tray.is_ok()
            && native::taskbar_available();
        (placement_path, maximized, start_hidden)
    };
    #[cfg(not(windows))]
    let (restore_maximized, start_hidden) = (false, false);
    app.manage(Desktop {
        preferences: Mutex::new(preferences),
        native_available,
        path,
        #[cfg(windows)]
        placement_path,
        restore_maximized: AtomicBool::new(restore_maximized),
        state: Mutex::new(DesktopState {
            active: false,
            destination: None,
            revision: 0,
            navigation: 0,
            paused: false,
            recording: false,
        }),
        tray: tray.ok(),
        exiting: AtomicBool::new(false),
        capture_started: tokio::sync::Notify::new(),
    });
    if !start_hidden {
        open(app.handle(), None);
    }
    let app = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let desktop = app.state::<Desktop>();
        loop {
            desktop.capture_started.notified().await;
            while desktop.state.lock().unwrap().recording {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let handle = app.clone();
                if app
                    .run_on_main_thread(move || refresh_tray(&handle))
                    .is_err()
                {
                    return;
                }
            }
        }
    });
    Ok(())
}

fn build_tray(app: &App) -> tauri::Result<Tray> {
    let item = |id, label| MenuItem::with_id(app, id, label, true, None::<&str>);
    let capture = item("capture", "Capture incident")?;
    let monitoring = item("monitoring", "Pause monitoring")?;
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "Open NetScope")?,
            &capture,
            &monitoring,
            &item("recent", "Recent incidents")?,
            &item("settings", "Settings")?,
            &PredefinedMenuItem::separator(app)?,
            &item("exit", "Exit NetScope")?,
        ],
    )?;
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("NetScope · Monitoring")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => open(app, None),
            "capture" => {
                let _ = start_capture(app, "", "", None);
            }
            "monitoring" => {
                let paused = app.state::<monitoring::Control>().borrow().paused;
                let _ = set_monitoring_paused(app.clone(), !paused);
            }
            "recent" => open(app, Some(Destination::Incidents)),
            "settings" => open(app, Some(Destination::Settings)),
            "exit" => request_exit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                open(tray.app_handle(), None);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    Ok(Tray {
        icon: builder.build(app)?,
        capture,
        monitoring,
    })
}

#[tauri::command]
pub(crate) fn get_desktop_state(app: AppHandle) -> DesktopState {
    *app.state::<Desktop>().state.lock().unwrap()
}

#[tauri::command]
pub(crate) fn get_desktop_preferences(app: AppHandle) -> DesktopPreferences {
    let desktop = app.state::<Desktop>();
    let current = desktop.preferences.lock().unwrap();
    DesktopPreferences {
        preferences: current.preferences.clone(),
        tray_available: desktop.tray_available(),
        native_available: desktop.native_available,
        hotkey_error: current.hotkey_error,
        #[cfg(windows)]
        autostart: autostart::status(),
        #[cfg(not(windows))]
        autostart: "unavailable",
    }
}

#[tauri::command]
pub(crate) fn set_windows_autostart(
    app: AppHandle,
    enabled: bool,
) -> Result<DesktopPreferences, &'static str> {
    #[cfg(windows)]
    {
        let desktop = app.state::<Desktop>();
        autostart::set(
            enabled,
            desktop.path.parent().expect("desktop data directory"),
        )?;
        Ok(get_desktop_preferences(app))
    }
    #[cfg(not(windows))]
    {
        let _ = (app, enabled);
        Err("Windows startup registration is unavailable.")
    }
}

#[tauri::command]
pub(crate) fn set_desktop_preferences(
    app: AppHandle,
    preferences: Preferences,
    retry_hotkey: Option<bool>,
) -> Result<DesktopPreferences, &'static str> {
    let desktop = app.state::<Desktop>();
    if preferences.hotkey.len() > 64 {
        return Err("The hotkey combination is too long.");
    }
    let mut current = desktop.preferences.lock().unwrap();
    if !desktop.native_available && (preferences.hotkey_enabled || preferences.notifications) {
        return Err("Windows desktop features are unavailable.");
    }
    #[cfg(windows)]
    {
        let previous = current.registered;
        let update_hotkey = retry_hotkey.unwrap_or(false)
            || current.preferences.hotkey_enabled != preferences.hotkey_enabled
            || current.preferences.hotkey != preferences.hotkey;
        let requested = if update_hotkey {
            preferences
                .hotkey_enabled
                .then(|| native::Hotkey::parse(&preferences.hotkey))
                .transpose()?
        } else {
            previous
        };
        // A failed new registration leaves the previous combination active.
        if requested != previous
            && let Some(key) = requested
        {
            key.register(&app)?;
        }
        if preferences.write(&desktop.path).is_err() {
            if requested != previous
                && let Some(key) = requested
            {
                key.unregister(&app);
            }
            return Err("Desktop settings could not be saved.");
        }
        if previous != requested
            && let Some(key) = previous
        {
            key.unregister(&app);
        }
        if current.preferences.notifications && !preferences.notifications {
            native::clear_notification(&app);
        }
        current.registered = requested;
        if update_hotkey {
            current.hotkey_error = None;
        }
    }
    #[cfg(not(windows))]
    preferences
        .write(&desktop.path)
        .map_err(|_| "Desktop settings could not be saved.")?;
    current.preferences = preferences;
    drop(current);
    Ok(get_desktop_preferences(app))
}

#[tauri::command]
pub(crate) fn set_monitoring_paused(app: AppHandle, paused: bool) -> Result<(), &'static str> {
    if app.state::<Desktop>().exiting.load(Ordering::Relaxed) {
        return Err("An exit decision is pending.");
    }
    monitoring::set_paused(
        &app.state::<monitoring::Control>(),
        &app.state::<incident::Engine>(),
        paused,
    )?;
    refresh_tray(&app);
    Ok(())
}

#[cfg(windows)]
pub(crate) fn handle_hotkey(app: &AppHandle, id: usize) -> bool {
    let Some(desktop) = app.try_state::<Desktop>() else {
        return false;
    };
    let registered = desktop.preferences.lock().unwrap().registered;
    if registered.is_some_and(|key| key.id() as usize == id) {
        let _ = start_capture(app, "", "", None);
        return true;
    }
    false
}

fn publish(app: &AppHandle, active: bool, destination: Option<Destination>) {
    let desktop = app.state::<Desktop>();
    let state = {
        let mut state = desktop.state.lock().unwrap();
        if state.active == active && destination.is_none() {
            return;
        }
        state.active = active;
        state.revision += 1;
        if destination.is_some() {
            state.destination = destination;
            state.navigation += 1;
        }
        *state
    };
    let _ = app.emit_to("main", STATE_EVENT, state);
}

pub(crate) fn open(app: &AppHandle, destination: Option<Destination>) {
    let Some(desktop) = app.try_state::<Desktop>() else {
        return;
    };
    if desktop.exiting.load(Ordering::Relaxed) {
        return;
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        if desktop.restore_maximized.swap(false, Ordering::Relaxed) {
            let _ = window.maximize();
        }
        let _ = window.set_focus();
        publish(app, true, destination);
    }
}

pub(crate) fn window_event(window: &Window, event: &WindowEvent) {
    let app = window.app_handle();
    let Some(desktop) = app.try_state::<Desktop>() else {
        return;
    };
    if window.label() != "main" || desktop.exiting.load(Ordering::Relaxed) {
        if window.label() == "main"
            && let WindowEvent::CloseRequested { api, .. } = event
        {
            api.prevent_close();
        }
        return;
    }
    let (close_to_tray, minimize_to_tray) = {
        let prefs = desktop.preferences.lock().unwrap();
        (
            prefs.preferences.close_to_tray,
            prefs.preferences.minimize_to_tray,
        )
    };
    match event {
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let hide = desktop.tray_available() && close_to_tray;
            if hide {
                save_window(app, desktop.inner());
            }
            if hide && window.hide().is_ok() {
                publish(app, false, None);
            } else {
                request_exit(app);
            }
        }
        WindowEvent::Resized(_) | WindowEvent::Focused(true) => {
            let minimized = window.is_minimized().unwrap_or(false);
            if minimized
                && window.is_visible().unwrap_or(false)
                && desktop.tray_available()
                && minimize_to_tray
            {
                save_window(app, desktop.inner());
                let _ = window.hide();
            }
            let visible = window.is_visible().unwrap_or(true);
            publish(app, visible && !minimized, None);
        }
        _ => {}
    }
}

fn save_window(app: &AppHandle, desktop: &Desktop) {
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window("main")
        && window.is_visible().unwrap_or(false)
    {
        placement::save(&window, &desktop.placement_path);
    }
    #[cfg(not(windows))]
    let _ = (app, desktop);
}

pub(crate) fn start_capture(
    app: &AppHandle,
    title: &str,
    description: &str,
    selected: Option<u32>,
) -> Result<String, &'static str> {
    let desktop = app.state::<Desktop>();
    if desktop.exiting.load(Ordering::Relaxed) {
        return Err("An exit decision is pending.");
    }
    refresh_tray(app);
    let result = app
        .state::<incident::Engine>()
        .start(title, description, selected);
    refresh_tray(app);
    if result.is_ok() {
        notify(app, "Incident capture started.");
        desktop.capture_started.notify_one();
    }
    result
}

pub(crate) fn refresh_tray(app: &AppHandle) {
    let desktop = app.state::<Desktop>();
    let incidents = app.state::<incident::Engine>();
    let recording = incidents.is_capturing();
    let paused = app.state::<monitoring::Control>().borrow().paused;
    let (was_recording, snapshot) = {
        let mut state = desktop.state.lock().unwrap();
        if (state.recording, state.paused) == (recording, paused) {
            return;
        }
        let was_recording = state.recording;
        state.recording = recording;
        state.paused = paused;
        state.revision += 1;
        (was_recording, *state)
    };
    if let Some(tray) = &desktop.tray {
        let _ = tray.capture.set_enabled(!recording && !paused);
        let _ = tray.capture.set_text(if recording {
            "Recording incident…"
        } else {
            "Capture incident"
        });
        let _ = tray.monitoring.set_enabled(!recording);
        let _ = tray.monitoring.set_text(if paused {
            "Resume monitoring"
        } else {
            "Pause monitoring"
        });
        let _ = tray.icon.set_tooltip(Some(if recording {
            "NetScope · Monitoring · Recording incident"
        } else if paused {
            "NetScope · Paused"
        } else {
            "NetScope · Monitoring"
        }));
    }
    let _ = app.emit_to("main", STATE_EVENT, snapshot);
    if was_recording && !recording && !desktop.exiting.load(Ordering::Relaxed) {
        notify(
            app,
            if incidents.completed_with_full_coverage() {
                "Incident capture completed."
            } else {
                "Incident capture completed with limited coverage."
            },
        );
    }
}

fn notify(app: &AppHandle, message: &'static str) {
    #[cfg(windows)]
    {
        let desktop = app.state::<Desktop>();
        if desktop.native_available
            && desktop
                .preferences
                .lock()
                .unwrap()
                .preferences
                .notifications
        {
            native::notify(app, message);
        }
    }
    #[cfg(not(windows))]
    let _ = (app, message);
}

fn request_exit(app: &AppHandle) {
    let desktop = app.state::<Desktop>();
    if desktop.exiting.swap(true, Ordering::Relaxed) {
        return;
    }
    let incidents = app.state::<incident::Engine>();
    if incidents.has_unsaved_capture() && !confirm_exit(app) {
        desktop.exiting.store(false, Ordering::Relaxed);
        refresh_tray(app);
        open(app, Some(Destination::Incidents));
        return;
    }
    save_window(app, desktop.inner());
    app.exit(0);
}

#[cfg(windows)]
fn confirm_exit(app: &AppHandle) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
    };

    let Some(window) = app.get_webview_window("main") else {
        return false;
    };
    let Ok(owner) = window.hwnd() else {
        return false;
    };
    let caption: Vec<u16> = "Exit NetScope?".encode_utf16().chain([0]).collect();
    let message: Vec<u16> =
        "Exiting NetScope will discard your unsaved incident captures.\n\nChoose No to return to NetScope and save them in Incidents."
            .encode_utf16()
            .chain([0])
            .collect();
    // Both strings are NUL-terminated and the owner stays alive during the modal prompt.
    unsafe {
        MessageBoxW(
            owner.0 as _,
            message.as_ptr(),
            caption.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND,
        ) == IDYES
    }
}

#[cfg(not(windows))]
fn confirm_exit(_: &AppHandle) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_default_to_normal_window_behavior() {
        assert_eq!(
            serde_json::from_str::<Preferences>("{}").unwrap(),
            Preferences::default()
        );
        assert_eq!(
            serde_json::from_str::<Preferences>(r#"{"closeToTray":true}"#).unwrap(),
            Preferences {
                close_to_tray: true,
                ..Preferences::default()
            }
        );
    }

    #[test]
    fn preferences_replace_an_existing_file_and_handle_invalid_data() {
        let dir =
            std::env::temp_dir().join(format!("netscope-desktop-test-{}", std::process::id()));
        let path = dir.join("desktop.json");
        let enabled = Preferences {
            minimize_to_tray: true,
            close_to_tray: true,
            ..Preferences::default()
        };
        assert_eq!(Preferences::read(&path), Preferences::default());
        enabled.write(&path).unwrap();
        assert_eq!(Preferences::read(&path), enabled);
        Preferences::default().write(&path).unwrap();
        assert_eq!(Preferences::read(&path), Preferences::default());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::write(&path, "broken").unwrap();
        assert_eq!(Preferences::read(&path), Preferences::default());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
