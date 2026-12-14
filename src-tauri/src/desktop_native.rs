use crate::{desktop, incident, monitoring};
use tauri::{AppHandle, Manager};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Input::KeyboardAndMouse::{
            MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
        },
        Shell::{
            DefSubclassProc, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIIF_INFO, NIIF_RESPECT_QUIET_TIME,
            NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONHIDE, NIN_BALLOONTIMEOUT,
            NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass,
            Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            FindWindowW, IDI_APPLICATION, LoadIconW, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND,
            WM_APP, WM_HOTKEY, WM_NCDESTROY, WM_POWERBROADCAST,
        },
    },
};

const SUBCLASS: usize = 0x4e53;
const NOTIFICATION: u32 = WM_APP + 0x4e;
const NOTIFICATION_ICON: u32 = 0x4e53;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hotkey {
    modifiers: u32,
    key: u32,
}

impl Hotkey {
    pub(crate) fn parse(text: &str) -> Result<Self, &'static str> {
        const INVALID: &str = "Use Ctrl, Alt or Shift plus a letter, digit or F1–F24 (except F12).";
        let (prefix, key) = text.rsplit_once('+').ok_or(INVALID)?;
        let mut modifiers = 0;
        for part in prefix.split('+') {
            let modifier = match part.trim().to_ascii_lowercase().as_str() {
                "ctrl" => MOD_CONTROL,
                "alt" => MOD_ALT,
                "shift" => MOD_SHIFT,
                _ => return Err(INVALID),
            };
            if modifiers & modifier != 0 {
                return Err(INVALID);
            }
            modifiers |= modifier;
        }
        let key = key.trim().to_ascii_uppercase();
        let key = match key.as_bytes() {
            [byte] if byte.is_ascii_alphanumeric() => u32::from(*byte),
            _ => key
                .strip_prefix('F')
                .and_then(|number| number.parse::<u32>().ok())
                .filter(|number| (1..=24).contains(number) && *number != 12)
                .map(|number| 0x6f + number)
                .ok_or(INVALID)?,
        };
        Ok(Self { modifiers, key })
    }

    pub(crate) fn id(self) -> i32 {
        (self.modifiers * 256 + self.key) as i32
    }

    pub(crate) fn register(self, app: &AppHandle) -> Result<(), &'static str> {
        let hwnd = hwnd(app).ok_or("Global hotkeys are unavailable.")?;
        // The Settings command and setup run on the thread that owns the main HWND.
        if unsafe { RegisterHotKey(hwnd, self.id(), self.modifiers | MOD_NOREPEAT, self.key) } == 0
        {
            return Err("The hotkey could not be registered. Choose another combination.");
        }
        Ok(())
    }

    pub(crate) fn unregister(self, app: &AppHandle) {
        if let Some(hwnd) = hwnd(app) {
            unsafe { UnregisterHotKey(hwnd, self.id()) };
        }
    }
}

fn hwnd(app: &AppHandle) -> Option<HWND> {
    app.get_webview_window("main")
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as _)
}

pub(crate) fn taskbar_available() -> bool {
    !unsafe { FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), std::ptr::null()) }.is_null()
}

pub(crate) fn attach(app: &AppHandle) -> bool {
    let Some(hwnd) = hwnd(app) else { return false };
    let handle = Box::into_raw(Box::new(app.clone()));
    // comctl32 stores the pointer until WM_NCDESTROY or a failed installation.
    unsafe {
        if SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS, handle as usize) != 0 {
            return true;
        }
        drop(Box::from_raw(handle));
    }
    false
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    match message {
        WM_POWERBROADCAST if matches!(wparam as u32, PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC) => {
            let app = unsafe { &*(data as *const AppHandle) };
            if let (Some(control), Some(incidents)) = (
                app.try_state::<monitoring::Control>(),
                app.try_state::<incident::Engine>(),
            ) {
                monitoring::power_change(&control, &incidents, wparam as u32 == PBT_APMSUSPEND);
            }
            return 1;
        }
        WM_HOTKEY => {
            // The installed subclass owns this reference for the lifetime of the HWND.
            let app = unsafe { &*(data as *const AppHandle) };
            if desktop::handle_hotkey(app, wparam) {
                return 0;
            }
        }
        NOTIFICATION => {
            if matches!(
                lparam as u32,
                NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT | NIN_BALLOONUSERCLICK
            ) {
                delete_notification(hwnd);
            }
            return 0;
        }
        WM_NCDESTROY => {
            delete_notification(hwnd);
            // The subclass is being removed and will no longer use its reference data.
            unsafe {
                RemoveWindowSubclass(hwnd, Some(window_proc), SUBCLASS);
                drop(Box::from_raw(data as *mut AppHandle));
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

fn notification(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: NOTIFICATION_ICON,
        ..Default::default()
    }
}

fn delete_notification(hwnd: HWND) {
    unsafe { Shell_NotifyIconW(NIM_DELETE, &notification(hwnd)) };
}

pub(crate) fn clear_notification(app: &AppHandle) {
    if let Some(hwnd) = hwnd(app) {
        delete_notification(hwnd);
    }
}

pub(crate) fn notify(app: &AppHandle, message: &'static str) {
    let Some(hwnd) = hwnd(app) else { return };
    let mut icon = notification(hwnd);
    icon.uFlags = NIF_INFO | NIF_MESSAGE | NIF_ICON;
    icon.uCallbackMessage = NOTIFICATION;
    icon.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
    for (unit, text) in icon.szInfoTitle.iter_mut().zip("NetScope".encode_utf16()) {
        *unit = text;
    }
    for (unit, text) in icon.szInfo.iter_mut().zip(message.encode_utf16()) {
        *unit = text;
    }
    // The notification area supports transient icons for unpackaged Win32 applications.
    unsafe {
        icon.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        if Shell_NotifyIconW(NIM_MODIFY, &icon) == 0 {
            Shell_NotifyIconW(NIM_ADD, &icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combinations_ignore_modifier_order_and_case() {
        let default = Hotkey::parse("Ctrl+Alt+F9").unwrap();
        assert!(Hotkey::parse(" alt + CTRL + f9 ").unwrap() == default);
        assert_ne!(default.id(), Hotkey::parse("Ctrl+Shift+F9").unwrap().id());
        assert_ne!(default.id(), Hotkey::parse("Ctrl+Alt+F10").unwrap().id());
    }

    #[test]
    fn combinations_require_supported_key_and_unique_modifier() {
        for invalid in [
            "F9",
            "Ctrl+Ctrl+F9",
            "Ctrl+F12",
            "Win+F9",
            "Ctrl+",
            "Ctrl+F25",
        ] {
            assert!(Hotkey::parse(invalid).is_err(), "{invalid}");
        }
    }
}
