//! synxengine: animated ASCII art behind the desktop icons.
//!
//! The process that stays running only plays reels. It never loads the script engine: recording
//! happens in a short-lived copy of this exe (`--record`), so its memory goes away with it.
#![windows_subsystem = "windows"]
mod desktop;
mod player;

use common::{
    HOST_CLASS, ICON, MSG_CHECKED, MSG_RECORDED, MSG_RELOAD, autostart,
    config::{self, Config, Fit, cache_dir, early_path, reel_path},
    monitor::{Monitor, monitors, wide},
    reel::Reel,
    style::Style,
    update,
};
use player::Player;
use std::{
    cell::RefCell,
    collections::HashSet,
    env, fs,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        LibraryLoader::GetModuleHandleW, Power::*, RemoteDesktop::*, SystemServices::GUID_CONSOLE_DISPLAY_STATE,
        Threading::*,
    },
    UI::{Accessibility::*, Shell::*, WindowsAndMessaging::*},
};
use windows_sys::w;

static LIBRARY: &[u8] = include_bytes!("../../../assets/library.bin");

/// `common` has the other messages.
const MSG_TRAY: u32 = WM_APP + 3;
/// Timers: the regular check, the one right after windows changed, the one that waits for the screen
/// resolution to settle, and the one for the next look at GitHub.
const WATCH: usize = 1;
const SOON: usize = 2;
const RESIZED: usize = 3;
const UPDATE: usize = 4;
/// Seconds until the first look for an update, the next one, and one after a failure.
const UPDATES: [u32; 3] = [15, 6 * 3600, 3600];
const SETTINGS: usize = 1;
const SHUFFLE: usize = 2;
const PAUSE: usize = 3;
const AUTOSTART: usize = 4;
const QUIT: usize = 5;
const CACHE_LIMIT: u64 = 64 << 20;
const DELETE_ON_CLOSE: u32 = 0x0400_0000;

/// The recordings being made, and a number that grows when they are no longer wanted.
static RECORDERS: Mutex<Vec<Child>> = Mutex::new(Vec::new());
static WANTED: AtomicUsize = AtomicUsize::new(0);

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["--record", piece, w, h, fit, fps, style] => {
            let done = record(piece, w, h, fit, fps, style);
            std::process::exit(i32::from(done.is_none()));
        }
        ["--shuffle"] => shuffle(false),
        ["--change"] => shuffle(true),
        // From the Start menu: the user wants to see something, not only a tray icon.
        ["--open"] => run(true),
        _ => run(false),
    }
}

/// Record one reel into the cache. Runs in its own process.
fn record(piece: &str, w: &str, h: &str, fit: &str, fps: &str, style: &str) -> Option<()> {
    if !config::is_slug(piece) {
        return None;
    }
    let style = Style::parse(style)?;
    let (w, h, max_fps, fit) = (w.parse().ok()?, h.parse().ok()?, fps.parse().ok()?, Fit::parse(fit)?);
    if !(1..=32768).contains(&w) || !(1..=32768).contains(&h) || !(1..=60).contains(&max_fps) {
        return None;
    }
    let path = reel_path(piece, w, h, fit, &style, max_fps);
    let want = engine::Want { w, h, fit, style, max_fps, budget: Duration::from_secs(8) };
    let early = early_path(&path);
    fs::create_dir_all(cache_dir()).ok()?;
    // The gallery and the wallpaper may want the same recording. One makes it, the other waits.
    // Windows lets go of the lock when its owner ends, also when it was killed.
    let lock_start = Instant::now();
    let _lock = loop {
        let lock = path.with_extension("lock");
        let open = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .custom_flags(DELETE_ON_CLOSE)
            .open(lock);
        if path.exists() {
            return Some(());
        }
        match open {
            Ok(file) => break file,
            Err(e) if matches!(e.raw_os_error(), Some(32 | 5)) && lock_start.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(40))
            }
            Err(_) => return None,
        }
    };
    trim_cache();
    if common::project::is_project(piece) {
        let project = common::project::Project::load(piece)?;
        return store(&path, &project.render(w, h, fit, max_fps));
    }
    let library = engine::Library::unpack(LIBRARY)?;
    let reel = engine::record(&library, piece, &want, |reel| {
        if store(&early, &reel).is_some() {
            unsafe { PostMessageW(host_window(), MSG_RECORDED, 0, 0) };
        }
    });
    let done = store(&path, &reel.ok()?);
    _ = fs::remove_file(early);
    done
}

/// Write to another name first, so nobody reads half a file.
fn store(path: &Path, reel: &Reel) -> Option<()> {
    let tmp = path.with_extension(std::process::id().to_string());
    fs::write(&tmp, reel.to_bytes()).ok()?;
    fs::rename(tmp, path).ok()
}

fn read(path: &Path) -> Option<Reel> {
    Reel::from_bytes(&fs::read(path).ok()?)
}

/// Drop the reels recorded longest ago once the cache is over its limit.
fn trim_cache() {
    let files = fs::read_dir(cache_dir()).into_iter().flatten().flatten();
    let mut files: Vec<_> =
        files.filter_map(|f| f.metadata().ok().map(|m| (m.modified().ok(), m.len(), f.path()))).collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, len, path) in files {
        if total <= CACHE_LIMIT {
            break;
        }
        total -= len;
        _ = fs::remove_file(path);
    }
}

/// Pick another piece for all monitors. `timed` keeps to the favourites if the user wants that.
fn shuffle(timed: bool) {
    let mut c = Config::load();
    let mut pieces = Vec::new();
    if timed && c.only_favorites {
        pieces = c.favorites.clone();
    }
    if pieces.is_empty() {
        let Some(library) = engine::Library::unpack(LIBRARY) else { return };
        pieces = library.pieces();
        pieces.extend(common::project::list().into_iter().map(|(id, _)| id));
    }
    pieces.retain(|p| *p != c.piece);
    if pieces.is_empty() {
        return;
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as usize);
    c.piece = pieces[now % pieces.len()].clone();
    c.monitors.clear();
    if c.save().is_ok() {
        unsafe { PostMessageW(host_window(), MSG_RELOAD, 0, 0) };
    }
}

fn host_window() -> HWND {
    unsafe { FindWindowW(wide(HOST_CLASS).as_ptr(), null()) }
}

struct App {
    hwnd: HWND,
    config: Config,
    players: Vec<Player>,
    strip: Vec<u32>,
    /// Reels being recorded, or that could not be.
    asked: HashSet<PathBuf>,
    paused: bool,
    /// The session is locked, or the screens are off.
    away: bool,
    display_off: bool,
    taskbar_created: u32,
    /// When the piece that shows was picked.
    picked: Instant,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app, or does nothing when a nested message arrives while it is in use.
fn with(f: impl FnOnce(&mut App)) {
    APP.with(|a| {
        if let Ok(mut a) = a.try_borrow_mut()
            && let Some(a) = a.as_mut()
        {
            f(a);
        }
    });
}

fn run(gallery: bool) {
    if !host_window().is_null() {
        return open_settings();
    }
    config::migrate();
    stay_in_background();
    if gallery {
        open_settings();
    }
    unsafe {
        let class = wide(HOST_CLASS);
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(host_proc);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        wc.lpfnWndProc = Some(view_proc);
        wc.lpszClassName = player::CLASS;
        RegisterClassW(&wc);
        // A hidden top-level window: message-only windows miss display and Explorer broadcasts.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        let app = App {
            hwnd,
            config: Config::load(),
            players: Vec::new(),
            strip: Vec::new(),
            asked: HashSet::new(),
            paused: false,
            away: false,
            display_off: false,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            picked: Instant::now(),
        };
        APP.set(Some(app));
        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        RegisterPowerSettingNotification(hwnd.cast(), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
        for (first, last) in
            [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MINIMIZEEND)]
        {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            SetWinEventHook(first, last, null_mut(), Some(windows_changed), 0, 0, flags);
        }
        with(|a| {
            a.tray(NIM_ADD);
            a.rebuild(true);
            a.update_in(UPDATES[0]);
        });
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }
}

impl App {
    /// Make the windows match the monitors. Needed at start, on display changes and when
    /// Explorer restarts, because it owns the parent window.
    ///
    /// `hidden` is passed on to `load`.
    fn rebuild(&mut self, hidden: bool) {
        let monitors = monitors();
        let same = self.players.iter().map(|p| &p.monitor).eq(&monitors);
        if !(same && self.players.iter().all(|p| unsafe { IsWindow(p.hwnd) } != 0)) {
            self.players.clear();
            if let Some(layer) = desktop::layer() {
                self.players = monitors.into_iter().filter_map(|m| Player::open(m, &layer)).collect();
            }
        }
        self.watch();
        self.load(hidden);
    }

    fn reel_for(&self, m: &Monitor) -> PathBuf {
        let c = &self.config;
        reel_path(c.piece_for(&m.id), m.area.w as u32, m.area.h as u32, c.fit, &c.style, c.max_fps)
    }

    /// Give every player its reel, and record the ones that do not exist yet. Behind a game that
    /// changed the resolution that would be for nothing, so `hidden` says whether to do it there.
    fn load(&mut self, hidden: bool) {
        let mut jobs = Vec::new();
        for i in 0..self.players.len() {
            let path = self.reel_for(&self.players[i].monitor);
            if self.players[i].shows(&path) {
                continue;
            }
            if let Some(reel) = read(&path) {
                self.asked.remove(&path);
                self.players[i].show(path, reel);
                continue;
            }
            // The start of the loop may be there already, also from a preview in the gallery.
            let early = early_path(&path);
            if !self.players[i].shows(&early)
                && let Some(reel) = read(&early)
            {
                self.players[i].show(early, reel);
            }
            if (hidden || self.players[i].visible) && self.asked.insert(path) {
                let m = &self.players[i].monitor;
                jobs.push([
                    self.config.piece_for(&m.id).to_string(),
                    m.area.w.to_string(),
                    m.area.h.to_string(),
                    self.config.fit.name().into(),
                    self.config.max_fps.to_string(),
                    self.config.style.key(),
                ]);
            }
        }
        if jobs.is_empty() {
            return;
        }
        let hwnd = self.hwnd as isize;
        let wanted = WANTED.load(Ordering::Relaxed);
        std::thread::spawn(move || {
            for job in jobs {
                if !run_recorder(job, wanted) {
                    return;
                }
                unsafe { PostMessageW(hwnd as HWND, MSG_RECORDED, 0, 0) };
            }
        });
    }

    /// Play only what can be seen, and stop even this check while nobody can look.
    fn watch(&mut self) {
        let away = self.away || self.display_off;
        unsafe {
            if away || self.paused {
                KillTimer(self.hwnd, WATCH);
            } else {
                SetCoalescableTimer(self.hwnd, WATCH, 1000, None, 500);
            }
        }
        let stop = away || self.paused || (self.config.pause_on_battery && on_battery());
        let covered = if stop { Vec::new() } else { desktop::covered(self.players.iter().map(|p| p.monitor.area)) };
        let mut revealed = false;
        for (i, p) in self.players.iter_mut().enumerate() {
            let visible = !stop && (!covered[i] || cfg!(feature = "always-play"));
            if visible {
                p.settle();
                revealed |= !p.visible;
            }
            p.visible = visible;
            p.run(visible);
        }
        if revealed {
            self.load(false);
        }
        let every = Duration::from_secs(u64::from(self.config.change_every) * 60);
        if !every.is_zero() && !stop && self.picked.elapsed() >= every {
            self.picked = Instant::now();
            run_self("--change");
        }
    }

    /// Look for an update after this many seconds, if the user wants that.
    fn update_in(&self, seconds: u32) {
        unsafe {
            if self.config.updates {
                SetCoalescableTimer(self.hwnd, UPDATE, seconds * 1000, None, seconds * 100);
            } else {
                KillTimer(self.hwnd, UPDATE);
            }
        }
    }

    fn tray(&self, action: u32) {
        unsafe {
            let mut d: NOTIFYICONDATAW = std::mem::zeroed();
            d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            d.hWnd = self.hwnd;
            d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            d.uCallbackMessage = MSG_TRAY;
            for (to, c) in d.szTip.iter_mut().zip("synxengine".encode_utf16()) {
                *to = c;
            }
            if action == NIM_ADD {
                d.hIcon = icon();
            }
            Shell_NotifyIconW(action, &d);
            DestroyIcon(d.hIcon);
        }
    }

    fn command(&mut self, id: usize) {
        match id {
            SETTINGS => open_settings(),
            SHUFFLE => run_self("--shuffle"),
            PAUSE => {
                self.paused = !self.paused;
                self.watch();
            }
            AUTOSTART => autostart::set(!autostart::is_on()),
            QUIT => unsafe { _ = DestroyWindow(self.hwnd) },
            _ => {}
        }
    }
}

/// Record one reel in another process. Returns false when it was stopped because the settings
/// changed again.
fn run_recorder(job: [String; 6], wanted: usize) -> bool {
    let quiet = BELOW_NORMAL_PRIORITY_CLASS | CREATE_NO_WINDOW;
    let start = || Command::new(env::current_exe()?).arg("--record").args(job).creation_flags(quiet).spawn();
    let id = {
        let mut recorders = RECORDERS.lock().unwrap();
        if wanted != WANTED.load(Ordering::Relaxed) {
            return false;
        }
        let Ok(child) = start() else { return false };
        recorders.push(child);
        recorders[recorders.len() - 1].id()
    };
    loop {
        std::thread::sleep(Duration::from_millis(40));
        let mut recorders = RECORDERS.lock().unwrap();
        let Some(i) = recorders.iter().position(|c| c.id() == id) else { return false };
        if !matches!(recorders[i].try_wait(), Ok(None)) {
            _ = recorders.swap_remove(i).wait();
            return true;
        }
    }
}

/// Ask Windows for the efficient cores and clocks, so games keep the fast ones.
fn stay_in_background() {
    let eco = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    };
    let size = size_of_val(&eco) as u32;
    // Windows 10 before 1709 does not know this, and then nothing changes.
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const eco).cast(), size) };
}

fn on_battery() -> bool {
    unsafe {
        let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
        GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus == 0
    }
}

fn run_self(arg: &str) {
    run_next("synxengine.exe", &[arg]);
}

fn open_settings() {
    run_next("synxengine-settings.exe", &[]);
}

/// Run a program from the folder of this one.
fn run_next(name: &str, args: &[&str]) {
    if let Ok(exe) = env::current_exe() {
        _ = Command::new(exe.with_file_name(name)).args(args).spawn();
    }
}

/// The icon in this exe, at the size the tray uses.
fn icon() -> HICON {
    unsafe {
        let n = GetSystemMetrics(SM_CXSMICON);
        LoadImageW(GetModuleHandleW(null()), ICON, IMAGE_ICON, n, n, LR_DEFAULTCOLOR)
    }
}

fn show_menu(hwnd: HWND, paused: bool) -> usize {
    unsafe {
        let menu = CreatePopupMenu();
        let check = |on: bool| if on { MF_CHECKED } else { 0 };
        AppendMenuW(menu, 0, SETTINGS, w!("Settings..."));
        AppendMenuW(menu, 0, SHUFFLE, w!("Random piece"));
        AppendMenuW(menu, check(paused), PAUSE, w!("Pause"));
        AppendMenuW(menu, check(autostart::is_on()), AUTOSTART, w!("Start with Windows"));
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, 0, QUIT, w!("Quit"));
        let mut p = std::mem::zeroed();
        GetCursorPos(&mut p);
        // Without this the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, p.x, p.y, 0, hwnd, null());
        DestroyMenu(menu);
        id as usize
    }
}

/// Another window came to the front, was minimised or restored, or stopped moving. Wait a moment,
/// because these come in groups, and check then instead of at the next full second.
unsafe extern "system" fn windows_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    with(|a| {
        if !(a.paused || a.away || a.display_off) {
            unsafe { SetTimer(a.hwnd, SOON, 60, None) };
        }
    });
}

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            if wp != WATCH {
                unsafe { KillTimer(hwnd, wp) };
            }
            with(|a| match wp {
                RESIZED => a.rebuild(false),
                UPDATE => {
                    // The installer looks, in its own process. It says when it is done. Until then,
                    // assume that it failed.
                    run_next(update::PROGRAM, &[update::CHECK]);
                    a.update_in(UPDATES[2]);
                }
                _ => a.watch(),
            });
        }
        WM_DISPLAYCHANGE => unsafe { _ = SetTimer(hwnd, RESIZED, 700, None) },
        MSG_RECORDED => with(|a| a.load(false)),
        MSG_CHECKED => with(|a| a.update_in(UPDATES[1])),
        MSG_RELOAD => with(|a| {
            let new = Config::load();
            if (&new.piece, &new.monitors, new.change_every)
                != (&a.config.piece, &a.config.monitors, a.config.change_every)
            {
                a.picked = Instant::now();
            }
            let updates = new.updates != a.config.updates;
            a.config = new;
            if updates {
                a.update_in(UPDATES[0]);
            }
            // Moving a slider asks for one recording after another. Only the last one counts.
            WANTED.fetch_add(1, Ordering::Relaxed);
            RECORDERS.lock().unwrap().drain(..).for_each(|mut child| _ = child.kill());
            a.asked.clear();
            a.load(true);
            a.watch();
        }),
        MSG_TRAY if lp as u32 == WM_LBUTTONUP => open_settings(),
        MSG_TRAY if lp as u32 == WM_RBUTTONUP => {
            let mut paused = false;
            with(|a| paused = a.paused);
            // The app must not be borrowed while the menu runs, or the wallpaper would freeze.
            let id = show_menu(hwnd, paused);
            if id == QUIT {
                unsafe { DestroyWindow(hwnd) };
            } else {
                with(|a| a.command(id));
            }
        }
        WM_WTSSESSION_CHANGE => with(|a| {
            match wp as u32 {
                WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT => a.away = true,
                WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT => a.away = false,
                _ => {}
            }
            a.watch();
        }),
        WM_POWERBROADCAST => {
            if wp as u32 == PBT_POWERSETTINGCHANGE {
                // SAFETY: Windows passes this struct with this event. The state is one DWORD.
                let state = unsafe { (*(lp as *const POWERBROADCAST_SETTING)).Data[0] };
                with(|a| {
                    a.display_off = state == 0;
                    a.watch();
                });
            }
            return 1;
        }
        WM_DESTROY => {
            with(|a| {
                a.tray(NIM_DELETE);
                a.players.clear();
            });
            unsafe { PostQuitMessage(0) };
        }
        _ => {
            let mut explorer_restarted = false;
            with(|a| explorer_restarted = msg == a.taskbar_created);
            if !explorer_restarted {
                return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
            }
            with(|a| {
                a.tray(NIM_ADD);
                a.rebuild(true);
            });
        }
    }
    0
}

unsafe extern "system" fn view_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let on = |f: fn(&mut Player, &mut Vec<u32>)| {
        with(|a| {
            if let Some(p) = a.players.iter_mut().find(|p| p.hwnd == hwnd) {
                f(p, &mut a.strip);
            }
        });
    };
    match msg {
        WM_TIMER => on(Player::tick),
        WM_PAINT => on(|p, strip| p.paint(strip)),
        WM_ERASEBKGND => return 1,
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    0
}
