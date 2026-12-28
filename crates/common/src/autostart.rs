//! "Start with Windows", through the current user's Run key.
use crate::monitor::wide;
use std::{env, ptr::null_mut};
use windows_sys::Win32::System::Registry::*;
use windows_sys::w;

const KEY: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: *const u16 = w!("synxengine");

pub fn is_on() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, KEY, NAME, RRF_RT_REG_SZ, null_mut(), null_mut(), null_mut()) == 0 }
}

/// Replace the entry of the old name.
pub(crate) fn migrate() {
    const OLD: *const u16 = w!("asciiwall");
    if unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, OLD) } == 0 {
        set(true);
    }
}

/// Both programs sit in one folder, and it is always the wallpaper that starts.
pub fn set(on: bool) {
    unsafe {
        if !on {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, NAME);
        } else if let Ok(exe) = env::current_exe() {
            let command = wide(&format!("\"{}\"", exe.with_file_name("synxengine.exe").display()));
            let size = size_of_val(&command[..]) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, KEY, NAME, REG_SZ, command.as_ptr().cast(), size);
        }
    }
}
