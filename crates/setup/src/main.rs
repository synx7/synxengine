//! Installs synxengine for the current user, without admin rights, and removes it again.
//!
//! `xtask dist` appends both programs, packed, to this one. The installed `uninstall.exe` is this
//! program without them.
//!
//! - no arguments: ask, then install
//! - `--silent`: install or update without questions
//! - `--uninstall [--silent]`: remove the programs, settings and cache. Keep user art.
#![windows_subsystem = "windows"]

use common::{HOST_CLASS, ICON, autostart, config, monitor::wide, pack};
use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::null,
    time::Duration,
};
use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile},
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{HSTRING, Interface},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{LibraryLoader::GetModuleHandleW, Registry::*},
    UI::{Controls::*, WindowsAndMessaging::*},
};
use windows_sys::w;

const NAME: &str = "synxengine";
const PROGRAMS: [&str; 2] = ["synxengine.exe", "synxengine-settings.exe"];
const UNINSTALLER: &str = "uninstall.exe";
/// The last 16 bytes of a setup file: the size of the packed programs, then this.
const MARK: &[u8; 8] = b"SYNXPACK";
const ENTRY: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\synxengine");
const INSTALL: i32 = 100;

type Res<T> = Result<T, String>;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let silent = has("--silent");
    let result = match args.iter().position(|a| a == "--remove") {
        Some(i) => remove(args.get(i + 1).map_or("", |s| s), silent),
        None if has("--uninstall") => uninstall(silent),
        None => install(silent),
    };
    if let Err(e) = result {
        if !silent {
            say(&e, MB_ICONERROR);
        }
        std::process::exit(1);
    }
}

fn say(message: &str, icon: MESSAGEBOX_STYLE) {
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(message).as_ptr(), wide(NAME).as_ptr(), icon) };
}

fn folder(var: &str) -> Res<PathBuf> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(format!("Windows does not say where {var} is."))
}

fn install_dir() -> Res<PathBuf> {
    Ok(folder("LOCALAPPDATA")?.join("Programs").join(NAME))
}

fn shortcut() -> Res<PathBuf> {
    Ok(folder("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{NAME}.lnk")))
}

/// This program without what was appended, and the two programs that were.
fn split(file: &[u8]) -> Option<(&[u8], [Vec<u8>; 2])> {
    let (rest, mark) = file.split_last_chunk::<8>()?;
    let (rest, size) = rest.split_last_chunk::<8>()?;
    if mark != MARK {
        return None;
    }
    let start = rest.len().checked_sub(u64::from_le_bytes(*size) as usize)?;
    let programs = pack::unpack(&rest[start..])?;
    let (first, programs) = programs.split_first_chunk::<8>()?;
    let (a, b) = programs.split_at_checked(u64::from_le_bytes(*first) as usize)?;
    Some((&rest[..start], [a.to_vec(), b.to_vec()]))
}

fn install(silent: bool) -> Res<()> {
    let me = env::current_exe().and_then(fs::read).map_err(|e| format!("Could not read this file: {e}"))?;
    let (bare, programs) = split(&me).ok_or("This setup file is damaged. Please download it again.")?;
    let dir = install_dir()?;
    let update = dir.join(PROGRAMS[0]).exists();
    let start = if silent {
        autostart::is_on()
    } else {
        match ask(update) {
            Some(start) => start,
            None => return Ok(()),
        }
    };
    close_running();
    fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    for (name, data) in PROGRAMS.iter().zip(&programs).chain([(&UNINSTALLER, &bare.to_vec())]) {
        replace(&dir.join(name), data).map_err(|e| format!("Could not write {name}: {e}"))?;
    }
    let app = dir.join(PROGRAMS[0]);
    make_shortcut(&app).map_err(|e| format!("Could not make the Start menu entry: {e}"))?;
    register(&dir, programs.iter().map(Vec::len).sum::<usize>() + bare.len());
    if start {
        autostart::enable(&app)
    } else {
        autostart::set(false)
    }
    let run = |exe: PathBuf| Command::new(exe).spawn().map(drop);
    run(app).map_err(|e| format!("Installed, but it did not start: {e}"))?;
    if !silent && !update {
        _ = run(dir.join(PROGRAMS[1]));
    }
    Ok(())
}

/// Ask before the first change. Returns whether to start with Windows, or nothing when cancelled.
fn ask(update: bool) -> Option<bool> {
    let verb = wide(if update { "Update" } else { "Install" });
    let title = wide(&format!("{} {NAME}", if update { "Update" } else { "Install" }));
    let words = wide(
        "Live ASCII art wallpapers for every monitor.\n\nInstalls for your account only and needs no admin rights. \
         Your settings are kept when you update.",
    );
    let check = wide("Start with Windows");
    let caption = wide(NAME);
    let buttons = [TASKDIALOG_BUTTON { nButtonID: INSTALL, pszButtonText: verb.as_ptr() }];
    unsafe {
        let mut c: TASKDIALOGCONFIG = std::mem::zeroed();
        c.cbSize = size_of::<TASKDIALOGCONFIG>() as u32;
        c.hInstance = GetModuleHandleW(null());
        c.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION;
        if !update || autostart::is_on() {
            c.dwFlags |= TDF_VERIFICATION_FLAG_CHECKED;
        }
        c.dwCommonButtons = TDCBF_CANCEL_BUTTON;
        c.pszWindowTitle = caption.as_ptr();
        c.Anonymous1.pszMainIcon = ICON;
        c.pszMainInstruction = title.as_ptr();
        c.pszContent = words.as_ptr();
        c.pszVerificationText = check.as_ptr();
        c.cButtons = 1;
        c.pButtons = buttons.as_ptr();
        c.nDefaultButton = INSTALL;
        let (mut pressed, mut checked) = (0, 0);
        if TaskDialogIndirect(&c, &mut pressed, std::ptr::null_mut(), &mut checked) != 0 {
            // No task dialogs here, for example in a stripped-down Windows.
            let yes = MessageBoxW(std::ptr::null_mut(), words.as_ptr(), title.as_ptr(), MB_OKCANCEL) == IDOK;
            return yes.then_some(true);
        }
        (pressed == INSTALL).then_some(checked != 0)
    }
}

/// Close the wallpaper and the gallery, wherever they run from.
fn close_running() {
    let find = || unsafe {
        let host: HWND = FindWindowW(wide(HOST_CLASS).as_ptr(), null());
        [host, FindWindowW(null(), wide(NAME).as_ptr())].into_iter().find(|h| !h.is_null())
    };
    for _ in 0..50 {
        let Some(window) = find() else { return };
        unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Swap a file for a new one. A recording may still run for some seconds and hold the old one.
fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, data)?;
    let mut tries = 0;
    loop {
        match fs::rename(&new, path) {
            Err(_) if tries < 100 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(150));
            }
            done => return done,
        }
    }
}

fn make_shortcut(app: &Path) -> windows::core::Result<()> {
    let to = shortcut().map_err(|_| windows::core::Error::empty())?;
    unsafe {
        _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(app))?;
        link.SetArguments(&HSTRING::from("--open"))?;
        link.SetDescription(&HSTRING::from("Live ASCII art wallpapers"))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(to.as_path()), true)
    }
}

/// The entry in the list of installed apps.
fn register(dir: &Path, size: usize) {
    let uninstaller = dir.join(UNINSTALLER);
    let texts = [
        ("DisplayName", NAME.to_string()),
        ("DisplayVersion", env!("CARGO_PKG_VERSION").into()),
        ("Publisher", "synx".into()),
        ("DisplayIcon", dir.join(PROGRAMS[0]).display().to_string()),
        ("InstallLocation", dir.display().to_string()),
        ("UninstallString", format!("\"{}\" --uninstall", uninstaller.display())),
        ("QuietUninstallString", format!("\"{}\" --uninstall --silent", uninstaller.display())),
    ];
    let numbers = [("EstimatedSize", size as u32 / 1024), ("NoModify", 1), ("NoRepair", 1)];
    let set = |name: &str, kind: u32, data: *const u8, len: usize| unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, ENTRY, wide(name).as_ptr(), kind, data.cast(), len as u32);
    };
    for (name, text) in texts {
        let text = wide(&text);
        set(name, REG_SZ, text.as_ptr().cast(), size_of_val(&text[..]));
    }
    for (name, n) in numbers {
        set(name, REG_DWORD, (&raw const n).cast(), 4);
    }
}

/// A program cannot delete itself while it runs, so a copy in the temp folder does the rest.
fn uninstall(silent: bool) -> Res<()> {
    let question =
        "Remove synxengine?\n\nThis also removes your settings and recorded wallpapers. Your own projects are kept.";
    let ask = || unsafe {
        let style = MB_YESNO | MB_ICONQUESTION;
        MessageBoxW(std::ptr::null_mut(), wide(question).as_ptr(), wide(NAME).as_ptr(), style) == IDYES
    };
    if !silent && !ask() {
        return Ok(());
    }
    let me = env::current_exe().map_err(|e| e.to_string())?;
    let copy = env::temp_dir().join("synxengine-uninstall.exe");
    fs::copy(&me, &copy).map_err(|e| format!("Could not start the removal: {e}"))?;
    let mut c = Command::new(copy);
    c.arg("--remove").arg(install_dir()?);
    if silent {
        c.arg("--silent");
    }
    // Not in the folder that is about to go.
    c.current_dir(env::temp_dir())
        .creation_flags(0)
        .spawn()
        .map_err(|e| format!("Could not start the removal: {e}"))?;
    Ok(())
}

fn remove(dir: &str, silent: bool) -> Res<()> {
    // Only ever the folder this program installs to, whatever the arguments say.
    let dir = Path::new(dir);
    if dir != install_dir()? {
        return Err("That is not where synxengine is installed.".into());
    }
    close_running();
    autostart::set(false);
    _ = fs::remove_file(shortcut()?);
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY) };
    _ = fs::remove_file(config::config_path());
    _ = fs::remove_dir_all(config::cache_dir());
    for data in config::data_dirs() {
        // Leave the user's artwork and any other personal files in place.
        _ = fs::remove_dir(data);
    }
    // The uninstaller that started this may need a moment to end.
    let mut tries = 0;
    while dir.exists() && fs::remove_dir_all(dir).is_err() {
        tries += 1;
        if tries == 100 {
            return Err(format!(
                "Some files are still in use. You can delete this folder yourself:\n{}",
                dir.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    if !silent {
        say("synxengine was removed.", MB_ICONINFORMATION);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_file(bare: &[u8], a: &[u8], b: &[u8]) -> Vec<u8> {
        let packed = pack::pack(&[&(a.len() as u64).to_le_bytes()[..], a, b].concat());
        [bare, &packed, &(packed.len() as u64).to_le_bytes(), MARK].concat()
    }

    #[test]
    fn a_setup_file_splits_into_what_went_in() {
        let (a, b) = (vec![7u8; 5000], (0..=255).cycle().take(9000).collect::<Vec<u8>>());
        let file = setup_file(b"program", &a, &b);
        assert_eq!(split(&file), Some((&b"program"[..], [a, b])));
    }

    #[test]
    fn damaged_files_are_refused() {
        let file = setup_file(b"program", &[1; 400], &[2; 400]);
        assert_eq!(split(&file[..file.len() - 1]), None);
        assert_eq!(split(b"short"), None);
        let mut long = file.clone();
        let at = long.len() - 16;
        long[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(split(&long), None);
    }
}
