//! Installs synxengine for the current user, without admin rights, and removes it again.
//!
//! `xtask dist` appends both programs, packed, to this one. The installed `synxengine-setup.exe` is this
//! program without them, and also looks for updates.
//!
//! - no arguments: ask, then install
//! - `--silent`: install or update without questions
//! - `--update [--manual]`: look for a newer release and install it, see `update`
//! - `--uninstall [--silent]`: remove the programs, settings and cache. Keep user art.
//!
//! An updater of any later version runs the new setup file with `--silent --from-update`. That and
//! the exit code `UNDONE` must keep their meaning.
#![windows_subsystem = "windows"]
mod http;
mod release;
mod swap;
mod update;

use common::{
    HOST_CLASS, ICON, autostart, config,
    monitor::wide,
    pack,
    update::{CHECK, MANUAL, PROGRAM, Report, Status, VERSION},
};
use std::{
    env, fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::null,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile},
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{HSTRING, Interface},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::*},
    UI::{Controls::*, WindowsAndMessaging::*},
};
use windows_sys::w;

const NAME: &str = "synxengine";
const PROGRAMS: [&str; 2] = ["synxengine.exe", "synxengine-settings.exe"];
/// What this program was called next to the others before it could update them.
const OLD_NAME: &str = "uninstall.exe";
/// The exit code when the new version did not start and the old one is back.
const UNDONE: i32 = 3;
/// The last 16 bytes of a setup file: the size of the packed programs, then this.
const MARK: &[u8; 8] = b"SYNXPACK";
const ENTRY: *const u16 = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\synxengine");
const INSTALL: i32 = 100;

type Res<T> = Result<T, String>;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if has(CHECK) {
        std::process::exit(i32::from(update::run(has(MANUAL)).is_err()));
    }
    let silent = has("--silent");
    let result = match args.iter().position(|a| a == "--remove") {
        Some(i) => remove(args.get(i + 1).map_or("", |s| s), silent),
        None if has("--uninstall") => uninstall(silent),
        None => match install(silent, has("--from-update")) {
            Ok(true) => Ok(()),
            Ok(false) if silent => std::process::exit(UNDONE),
            Ok(false) => Err("The new version did not start on this computer, so the old one is back.".into()),
            Err(e) => Err(e),
        },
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

/// Returns false when a new version did not start and the old one is back.
fn install(silent: bool, from_update: bool) -> Res<bool> {
    let me = env::current_exe().and_then(fs::read).map_err(|e| format!("Could not read this file: {e}"))?;
    let (bare, programs) = split(&me).ok_or("This setup file is damaged. Please download it again.")?;
    let dir = install_dir()?;
    let app = dir.join(PROGRAMS[0]);
    let update = app.exists();
    let start = if silent {
        autostart::is_on()
    } else {
        match ask(update) {
            Some(start) => start,
            None => return Ok(true),
        }
    };
    // The updater that runs this has its turn already.
    let _turn = if from_update { None } else { update::Turn::take(60_000) };
    // An update must not turn on a wallpaper that the user turned off, or close a window in use.
    let run = !from_update || !host().is_null();
    if !from_update {
        close(gallery);
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let files = [(PROGRAMS[0], &programs[0][..]), (PROGRAMS[1], &programs[1]), (PROGRAM, bare)];
    let swap = swap::Swap::new(&dir, &files).map_err(|e| format!("Could not write the programs: {e}"))?;
    // Everything is in place, so the wallpaper is gone only for a moment.
    close(host);
    if run && !starts(&app) {
        if !update {
            return Err("Installed, but the wallpaper did not start.".into());
        }
        close(host);
        swap.undo();
        _ = start_app(&app);
        return Ok(false);
    }
    swap::clean(&dir);
    _ = fs::remove_file(dir.join(OLD_NAME));
    if !update || shortcut()?.exists() {
        make_shortcut(&app).map_err(|e| format!("Could not make the Start menu entry: {e}"))?;
    }
    register(&dir, files.iter().map(|f| f.1.len()).sum());
    if start {
        autostart::enable(&app)
    } else {
        autostart::set(false)
    }
    _ = Report::new(if update { Status::Installed } else { Status::Current }).save();
    if !silent && !update {
        _ = Command::new(dir.join(PROGRAMS[1])).spawn();
    }
    Ok(true)
}

/// Start the wallpaper, and see whether it stays.
fn starts(app: &Path) -> bool {
    let Ok(mut child) = start_app(app) else { return false };
    let begin = Instant::now();
    let mut up: Option<Instant> = None;
    while begin.elapsed() < Duration::from_secs(15) {
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        if up.is_none() && owner(host()) == child.id() {
            up = Some(Instant::now());
        }
        if up.is_some_and(|up| up.elapsed() > Duration::from_secs(2)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    _ = child.kill();
    _ = child.wait();
    false
}

/// The updater runs at a low priority, which must not go over to the wallpaper.
fn start_app(app: &Path) -> std::io::Result<Child> {
    Command::new(app).creation_flags(NORMAL_PRIORITY_CLASS).spawn()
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

/// The hidden window of the wallpaper, or null.
fn host() -> HWND {
    unsafe { FindWindowW(wide(HOST_CLASS).as_ptr(), null()) }
}

/// The window of the gallery, or null. A folder window can have the same title.
fn gallery() -> HWND {
    let mut window = std::ptr::null_mut();
    loop {
        window = unsafe { FindWindowExW(std::ptr::null_mut(), window, null(), wide(NAME).as_ptr()) };
        if window.is_null() || program(owner(window)).contains("synxengine-settings") {
            return window;
        }
    }
}

/// The path of a running program, or nothing.
fn program(id: u32) -> String {
    let (mut path, mut n) = ([0u16; 1024], 1024);
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n) == 0 {
            n = 0;
        }
        CloseHandle(process);
    }
    String::from_utf16_lossy(&path[..n as usize])
}

/// The process of a window, or 0.
fn owner(window: HWND) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut id) };
    id
}

/// Close a program by its window, wherever it runs from. One that does not answer is ended.
fn close(find: fn() -> HWND) {
    let window = find();
    if window.is_null() {
        return;
    }
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, owner(window));
        PostMessageW(window, WM_CLOSE, 0, 0);
        if WaitForSingleObject(process, 5000) != 0 {
            TerminateProcess(process, 1);
            WaitForSingleObject(process, 2000);
        }
        CloseHandle(process);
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
    let uninstaller = dir.join(PROGRAM);
    let texts = [
        ("DisplayName", NAME.to_string()),
        ("DisplayVersion", VERSION.into()),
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
    let _turn = update::Turn::take(60_000);
    close(gallery);
    close(host);
    autostart::set(false);
    _ = fs::remove_file(shortcut()?);
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, ENTRY) };
    _ = fs::remove_file(config::config_path());
    _ = fs::remove_dir_all(config::cache_dir());
    _ = fs::remove_file(common::update::path());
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
