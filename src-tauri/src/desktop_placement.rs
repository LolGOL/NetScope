use crate::desktop::write_json;
use serde::{Deserialize, Serialize};
use std::{fs, mem::size_of, path::Path, ptr::null_mut};
use tauri::{Monitor, WebviewWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SWP_NOACTIVATE, SWP_NOZORDER,
    SetWindowPos, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

#[derive(Serialize, Deserialize)]
struct Placement {
    monitor: Option<String>,
    offset: [f64; 2],
    size: [f64; 2],
    maximized: bool,
}

fn fit_axis(offset: f64, size: f64, scale: f64, extent: u32) -> (i32, i32) {
    let extent = extent.min(i32::MAX as u32) as i32;
    let size = ((size * scale).round() as i32).clamp(1, extent);
    let offset = ((offset * scale).round() as i32).clamp(0, extent - size);
    (offset, size)
}

fn target_monitor(window: &WebviewWindow, saved: &Placement) -> Option<Monitor> {
    let monitors = window.available_monitors().ok()?;
    let named = saved.monitor.as_ref().and_then(|name| {
        let mut matches = monitors
            .iter()
            .filter(|monitor| monitor.name() == Some(name));
        matches.next().filter(|_| matches.next().is_none()).cloned()
    });
    named
        .or_else(|| window.primary_monitor().ok().flatten())
        .or_else(|| monitors.into_iter().next())
}

pub(super) fn restore(window: &WebviewWindow, path: &Path) -> bool {
    let saved: Option<Placement> = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let saved = saved.filter(|placement| {
        placement
            .size
            .iter()
            .all(|size| *size > 0.0 && size.is_finite())
            && placement.offset.iter().all(|offset| offset.is_finite())
    });
    let Some(saved) = saved else { return false };
    let Some(monitor) = target_monitor(window, &saved) else {
        return false;
    };
    let area = monitor.work_area();
    if area.size.width == 0 || area.size.height == 0 {
        return false;
    }
    let scale = monitor.scale_factor();
    let (x, width) = fit_axis(saved.offset[0], saved.size[0], scale, area.size.width);
    let (y, height) = fit_axis(saved.offset[1], saved.size[1], scale, area.size.height);
    let Ok(handle) = window.hwnd() else {
        return false;
    };
    let place = || unsafe {
        SetWindowPos(
            handle.0 as _,
            null_mut(),
            area.position.x.saturating_add(x),
            area.position.y.saturating_add(y),
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        ) != 0
    };
    // The first move can synchronously trigger a DPI change and its suggested rectangle.
    place() && place() && saved.maximized
}

pub(super) fn save(window: &WebviewWindow, path: &Path) {
    let (Ok(handle), Ok(Some(monitor))) = (window.hwnd(), window.current_monitor()) else {
        return;
    };
    let mut native = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(handle.0 as _, &mut native) } == 0 {
        return;
    }
    // For this ordinary top-level window the normal rectangle uses workspace coordinates.
    // Its offset from the monitor origin is the offset from the work area on screen.
    let rect = native.rcNormalPosition;
    let origin = monitor.position();
    let scale = monitor.scale_factor();
    let logical = |a: i32, b: i32| (f64::from(a) - f64::from(b)) / scale;
    let saved = Placement {
        monitor: monitor.name().cloned(),
        offset: [logical(rect.left, origin.x), logical(rect.top, origin.y)],
        size: [
            logical(rect.right, rect.left),
            logical(rect.bottom, rect.top),
        ],
        maximized: native.showCmd == SW_SHOWMAXIMIZED as u32
            || (native.showCmd == SW_SHOWMINIMIZED as u32
                && native.flags & WPF_RESTORETOMAXIMIZED != 0),
    };
    let _ = write_json(path, &saved);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_logical_size_and_clamps_to_the_current_work_area() {
        assert_eq!(fit_axis(80.0, 600.0, 1.5, 1200), (120, 900));
        assert_eq!(fit_axis(800.0, 600.0, 1.5, 1000), (100, 900));
        assert_eq!(fit_axis(-400.0, 900.0, 2.0, 800), (0, 800));
    }
}
