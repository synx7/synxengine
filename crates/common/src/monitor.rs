//! The connected monitors, in real pixels.
use std::ptr::{null, null_mut};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::HiDpi::*};
use windows_sys::core::BOOL;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Monitor {
    pub handle: isize,
    /// Survives reboots and port renumbering, unlike `\\.\DISPLAY1`.
    pub id: String,
    pub area: Area,
}

pub fn area(r: &RECT) -> Area {
    Area { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn narrow(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the vector below, and Windows fills the structs we size.
        unsafe {
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, (&raw mut info).cast()) != 0 {
                let mut dev: DISPLAY_DEVICEW = std::mem::zeroed();
                dev.cb = size_of::<DISPLAY_DEVICEW>() as u32;
                const INTERFACE_NAME: u32 = 1; // EDD_GET_DEVICE_INTERFACE_NAME
                let named = EnumDisplayDevicesW(info.szDevice.as_ptr(), 0, &mut dev, INTERFACE_NAME) != 0;
                let id = if named { narrow(&dev.DeviceID) } else { narrow(&info.szDevice) };
                (*(out as *mut Vec<Monitor>)).push(Monitor {
                    handle: m as isize,
                    id: id.replace('=', "_"),
                    area: area(&info.monitorInfo.rcMonitor),
                });
            }
        }
        1
    }
    let mut v: Vec<Monitor> = Vec::new();
    unsafe {
        // Without this, a program that has not set its awareness yet gets scaled sizes.
        let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        EnumDisplayMonitors(null_mut(), null(), Some(each), &raw mut v as LPARAM);
        SetThreadDpiAwarenessContext(before);
    }
    v
}
