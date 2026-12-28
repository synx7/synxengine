//! The Windows desktop: the layer behind the icons, and what covers it.
use common::monitor::{Area, area};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::WindowsAndMessaging::*,
};
use windows_sys::{core::BOOL, w};

/// Where a wallpaper window goes: its parent, and the window it sits right below.
pub struct Layer {
    pub parent: HWND,
    pub below: HWND,
    /// Windows 11 24H2 and later compose the desktop from layered children of Progman.
    pub layered: bool,
}

pub fn layer() -> Option<Layer> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), null());
        if progman.is_null() {
            return None;
        }
        // Asks Explorer to split the wallpaper from the icons, if it has not done so yet.
        SendMessageTimeoutW(progman, 0x052C, 0xD, 1, SMTO_NORMAL, 1000, null_mut());
        if GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP != 0 {
            let icons = FindWindowExW(progman, null_mut(), w!("SHELLDLL_DefView"), null());
            return Some(Layer { parent: progman, below: icons, layered: true });
        }
        // Older layout: the wallpaper layer is the WorkerW after the window that holds the icons.
        unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
            unsafe {
                if FindWindowExW(h, null_mut(), w!("SHELLDLL_DefView"), null()).is_null() {
                    return 1;
                }
                *(out as *mut HWND) = FindWindowExW(null_mut(), h, w!("WorkerW"), null());
                0
            }
        }
        let mut worker: HWND = null_mut();
        EnumWindows(Some(each), &raw mut worker as LPARAM);
        let parent = if worker.is_null() { progman } else { worker };
        Some(Layer { parent, below: null_mut(), layered: false })
    }
}

/// Monitors hidden behind a maximised or full-screen window.
pub fn covered(monitors: impl Iterator<Item = Area>) -> Vec<bool> {
    struct Scan {
        areas: Vec<Area>,
        hit: Vec<bool>,
    }
    unsafe extern "system" fn each(h: HWND, scan: LPARAM) -> BOOL {
        unsafe {
            let scan = &mut *(scan as *mut Scan);
            if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
                return 1;
            }
            // Windows come from the top down. "Show desktop" lifts the desktop over full-screen
            // apps without minimising them, so whatever lies below the desktop hides nothing.
            if is_desktop(h) {
                return 0;
            }
            // Overlays do not hide the wallpaper either.
            let style = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if style & (WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 {
                return 1;
            }
            let (mut frame, mut cloaked): (RECT, u32) = std::mem::zeroed();
            let size = size_of::<RECT>() as u32;
            if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut frame).cast(), size) != 0 {
                return 1;
            }
            let a = area(&frame);
            for (m, hit) in scan.areas.iter().zip(&mut scan.hit) {
                // A maximised window leaves the taskbar free, so allow for one on any edge.
                let wide = a.x <= m.x && a.x + a.w >= m.x + m.w;
                let tall = a.y <= m.y && a.y + a.h >= m.y + m.h;
                let maximised = IsZoomed(h) != 0 && MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == at(m);
                if *hit || !(wide && tall || maximised) {
                    continue;
                }
                DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
                *hit = cloaked == 0;
            }
            i32::from(scan.hit.iter().any(|h| !h))
        }
    }
    let areas: Vec<_> = monitors.collect();
    let mut scan = Scan { hit: vec![false; areas.len()], areas };
    unsafe { EnumWindows(Some(each), &raw mut scan as LPARAM) };
    scan.hit
}

fn at(a: &Area) -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: a.x + a.w / 2, y: a.y + a.h / 2 }, MONITOR_DEFAULTTONULL) }
}

fn is_desktop(h: HWND) -> bool {
    let mut name = [0u16; 16];
    let n = unsafe { GetClassNameW(h, name.as_mut_ptr(), name.len() as i32) };
    ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&name[..n as usize]).as_str())
}
