//! The window of synxengine, built with Rune. It runs only while it is open. Pick a picture, see it
//! move, and set it. The look follows synxclip and synxvoice, see `ui`.
#![windows_subsystem = "windows"]
mod canvas;
mod editor;
mod pages;
mod photo;
mod preview;
mod ui;

use common::{
    HOST_CLASS, ICON, MSG_RELOAD, autostart,
    config::{self, Config},
    monitor::{Monitor, monitors, wide},
    project,
    style::{Style, clean_chars},
    thumbs::{self, Thumbs},
    update::{self, Report, Status},
};
use preview::Job;
use rune::{App, AppSpec, ColorScheme, CpuFirst, Pixels, TextEdit, Titlebar, Tx};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    env,
    process::Command,
    ptr::null,
    sync::mpsc::{Sender, channel},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::GetDoubleClickTime, WindowsAndMessaging::*},
};

static INDEX: &str = include_str!("../../../assets/index.tsv");
static THUMBS: &[u8] = include_bytes!("../../../assets/thumbs.bin");
static LOGO_RGBA: &[u8] = include_bytes!("../../../assets/logo.bin");
const LOGO: (u32, u32) = (64, 48);
static FONTS: &[&[u8]] = &[
    include_bytes!("../fonts/ArchivoRegular.ttf"),
    include_bytes!("../fonts/ArchivoMedium.ttf"),
    include_bytes!("../fonts/ArchivoExpanded.ttf"),
    include_bytes!("../fonts/ArchivoSemiExpanded.ttf"),
];
const TITLE: &str = "synxengine";
/// The size of the window at first, and the smallest one.
const WINDOW: (f32, f32) = (1280., 800.);
const SMALLEST: (f32, f32) = (1040., 640.);
/// The space for the drawn monitors.
const DESK: (f32, f32) = (220., 124.);
/// The category of pieces the user marked.
const FAVORITES: &str = "Favourites";
const MINE: &str = "My art";
/// Started by `State::reopen`: wait for the old window to close.
const REOPEN: &str = "--reopen";

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Wallpapers,
    Look,
    Create,
    Settings,
}

struct Piece {
    slug: Cow<'static, str>,
    name: Cow<'static, str>,
    category: &'static str,
    note: &'static str,
}

impl Piece {
    fn custom((slug, name): (String, String)) -> Self {
        Self {
            slug: slug.into(),
            name: name.into(),
            category: MINE,
            note: "Saved with its own look and motion. Open in Create to edit a copy.",
        }
    }
}

/// A picture in the window, and the thread that draws it.
struct View {
    size: (u32, u32),
    picture: Pixels,
    jobs: Sender<Option<Job>>,
    job: Option<Job>,
}

impl View {
    fn new(size: (u32, u32)) -> View {
        let picture = Pixels::new();
        let (jobs, inbox) = channel();
        let out = picture.clone();
        std::thread::spawn(move || preview::run(inbox, out, Thumbs::new(THUMBS), minimised));
        View { size, picture, jobs, job: None }
    }

    fn show(&mut self, job: Option<Job>) {
        if self.job != job {
            self.job.clone_from(&job);
            _ = self.jobs.send(job);
        }
    }
}

/// One of the user's monitors, drawn on the large picture.
struct Screen {
    monitor: Monitor,
    /// Position in the drawing.
    at: (f32, f32),
    view: View,
}

struct State {
    pieces: Vec<Piece>,
    /// Name and size of each category, largest first.
    categories: Vec<(&'static str, usize)>,
    category: Option<&'static str>,
    /// Every category shows, not only the first few.
    all_categories: bool,
    /// What the target shows, playing in the full width of the window.
    hero: View,
    screens: Vec<Screen>,
    /// The monitor being changed, or none for all of them.
    target: Option<usize>,
    query: TextEdit,
    /// The picture clicked last, to tell a double click.
    clicked: Option<(usize, Instant)>,
    page: Page,
    editor: Option<Box<editor::Editor>>,
    handle: Option<rune::AppHandle<State>>,
    deleting: Option<String>,
    project_error: Option<&'static str>,
    /// The user's own characters, as typed.
    chars: TextEdit,
    autostart: bool,
    /// The wallpaper is on.
    running: bool,
    /// What the updater did last.
    update: Option<Report>,
    /// What the wallpaper shows, and what is chosen here.
    saved: Config,
    draft: Config,
    logo: Pixels,
    thumbs: RefCell<(Thumbs, HashMap<usize, Pixels>)>,
}

impl State {
    fn new() -> State {
        let piece = |line: &'static str| {
            let mut f = line.split('\t');
            Some(Piece { slug: f.next()?.into(), name: f.next()?.into(), category: f.next()?, note: f.next()? })
        };
        let mut pieces: Vec<Piece> = INDEX.lines().filter_map(piece).collect();
        let mut counts = BTreeMap::new();
        pieces.iter().for_each(|p| *counts.entry(p.category).or_insert(0) += 1);
        let mut categories: Vec<_> = counts.into_iter().collect();
        categories.sort_by_key(|c| std::cmp::Reverse(c.1));
        pieces.extend(project::list().into_iter().rev().map(Piece::custom));
        let saved = Config::load();
        let mut s = State {
            pieces,
            categories,
            category: None,
            all_categories: false,
            hero: View::new((0, 0)),
            screens: screens(),
            target: None,
            query: TextEdit::default(),
            clicked: None,
            page: Page::Wallpapers,
            editor: None,
            handle: None,
            deleting: None,
            project_error: None,
            chars: TextEdit::new(saved.style.chars.as_str()),
            autostart: autostart::is_on(),
            running: !host().is_null(),
            update: Report::load(),
            draft: saved.clone(),
            saved,
            logo: Pixels::from_rgba(LOGO.0, LOGO.1, LOGO_RGBA.to_vec()),
            thumbs: RefCell::new((Thumbs::new(THUMBS), HashMap::new())),
        };
        s.preview();
        s
    }

    fn slug_on(&self, screen: Option<usize>) -> &str {
        match screen.and_then(|i| self.screens.get(i)) {
            Some(s) => self.draft.piece_for(&s.monitor.id),
            None => &self.draft.piece,
        }
    }

    fn piece(&self, slug: &str) -> Option<usize> {
        self.pieces.iter().position(|p| p.slug == slug)
    }

    fn choose(&mut self, slug: &str) {
        self.deleting = None;
        self.project_error = None;
        match self.target.and_then(|i| self.screens.get(i)) {
            Some(s) => _ = self.draft.monitors.insert(s.monitor.id.clone(), slug.into()),
            None => {
                self.draft.piece = slug.into();
                self.draft.monitors.clear();
            }
        }
        self.preview();
    }

    /// A click looks at a picture. A double click sets it as wallpaper.
    fn click(&mut self, index: usize) {
        let double = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
        let again = self.clicked.is_some_and(|(last, when)| last == index && when.elapsed() < double);
        self.choose(&self.pieces[index].slug.clone());
        self.clicked = if again { None } else { Some((index, Instant::now())) };
        if again {
            self.apply();
        }
    }

    /// Any piece from the ones listed.
    fn surprise(&mut self) {
        let found = self.found();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as usize);
        if !found.is_empty() {
            self.choose(&self.pieces[found[now % found.len()]].slug.clone());
        }
    }

    /// Show the draft on the large picture and the drawn monitors, where it changed.
    fn preview(&mut self) {
        let shows = matches!(self.page, Page::Wallpapers | Page::Look);
        // The large picture is wide, so it shows the piece as on a wide monitor. With all monitors
        // chosen, that is the main one.
        let wide = |i: &usize| self.screens[*i].monitor.area.w > self.screens[*i].monitor.area.h;
        let main = self.screens.iter().position(|s| (s.monitor.area.x, s.monitor.area.y) == (0, 0));
        let any = (0..self.screens.len()).find(wide);
        let shape = self.target.filter(wide).or(main.filter(wide)).or(any).or(main).unwrap_or(0);
        let main = self.target.or(main).unwrap_or(0);
        let many = self.screens.len() > 1;
        for i in 0..self.screens.len() {
            let piece = self.slug_on(Some(i)).to_string();
            let index = self.piece(&piece).unwrap_or(0);
            let (fit, max_fps) = (self.draft.fit, self.draft.max_fps);
            let style = if project::is_project(&piece) { Style::default() } else { self.draft.style.clone() };
            let areas = [i, shape].map(|n| self.screens[n].monitor.area).map(|a| (a.w as u32, a.h as u32));
            let job = |view: (u32, u32), hero: bool| {
                let (piece, style, monitor) = (piece.clone(), style.clone(), areas[usize::from(hero)]);
                // A small monitor moves when the large picture shows another shape than it has.
                let plays = hero || (i == main && i != shape);
                (shows && view.0 > 0 && view.1 > 0).then_some(Job {
                    piece,
                    index,
                    monitor,
                    view,
                    fit,
                    style,
                    max_fps,
                    hero,
                    plays,
                })
            };
            if i == main {
                self.hero.show(job(self.hero.size, true));
            }
            let view = &mut self.screens[i].view;
            view.show(job(view.size, false).filter(|_| many));
        }
    }

    /// Take over what changed outside this window: the tray menu and the timer pick pieces too.
    /// Returns whether anything did.
    fn sync(&mut self) -> bool {
        let new = Config::load();
        if new == self.saved {
            return false;
        }
        let looking = (&self.draft.piece, &self.draft.monitors) != (&self.saved.piece, &self.saved.monitors);
        let draft = std::mem::replace(&mut self.draft, new.clone());
        if looking {
            (self.draft.piece, self.draft.monitors) = (draft.piece, draft.monitors);
        }
        self.saved = new;
        self.preview();
        true
    }

    fn mark(&mut self, slug: &str) {
        self.change(|c| match c.favorites.iter().position(|f| f == slug) {
            Some(i) => _ = c.favorites.remove(i),
            None => c.favorites.push(slug.into()),
        });
    }

    /// Put the draft on the desktop. This also turns the wallpaper on.
    fn apply(&mut self) {
        self.sync();
        self.saved = self.draft.clone();
        self.save();
        if !self.running {
            self.power();
        }
    }

    /// Turn the wallpaper on or off.
    fn power(&mut self) {
        let window = host();
        if !window.is_null() {
            unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
            self.running = false;
        } else if let Ok(exe) = env::current_exe() {
            self.running = Command::new(exe.with_file_name("synxengine.exe")).spawn().is_ok();
        }
    }

    /// Looks take effect at once, on the desktop too.
    fn restyle(&mut self, f: impl Fn(&mut Style)) {
        self.change(|c| f(&mut c.style));
    }

    /// Settings take effect at once. A piece that is only being looked at stays a draft.
    fn change(&mut self, f: impl Fn(&mut Config)) {
        self.sync();
        f(&mut self.draft);
        f(&mut self.saved);
        self.save();
        self.preview();
    }

    fn save(&self) {
        let window = host();
        if self.saved.save().is_ok() && !window.is_null() {
            unsafe { PostMessageW(window, MSG_RELOAD, 0, 0) };
        }
    }

    /// Look for a new version now, also when the user turned that off. The installer does it.
    fn check_updates(&mut self) {
        let exe = env::current_exe().map(|e| e.with_file_name(update::PROGRAM));
        let status = match exe.and_then(|e| Command::new(e).args([update::CHECK, update::MANUAL]).spawn()) {
            Ok(_) => Status::Checking,
            Err(_) => Status::Failed("Only the installed app can update itself.".into()),
        };
        self.update = Some(Report::new(status));
    }

    /// Close this window and open the version that was installed meanwhile.
    fn reopen(&mut self, tx: &mut Tx) {
        if let Ok(exe) = env::current_exe()
            && Command::new(exe).arg(REOPEN).spawn().is_ok()
        {
            tx.quit();
        }
    }

    /// Pieces in the chosen category whose name, category or description holds every search word.
    fn found(&self) -> Vec<usize> {
        let query = self.query.text.to_lowercase();
        let hit = |p: &Piece| {
            let shown = match self.category {
                Some(FAVORITES) => self.saved.favorites.iter().any(|id| id == &p.slug),
                Some(c) => c == p.category,
                None => true,
            };
            if !shown {
                return false;
            }
            let all = format!("{} {} {}", p.name, p.category, p.note).to_lowercase();
            query.split_whitespace().all(|w| all.contains(w))
        };
        let mut found: Vec<_> = (0..self.pieces.len()).filter(|&i| hit(&self.pieces[i])).collect();
        if self.category == Some(MINE) {
            found.reverse()
        }
        found
    }

    fn thumb(&self, index: usize) -> Pixels {
        let (thumbs, made) = &mut *self.thumbs.borrow_mut();
        if made.len() > 60 {
            made.clear();
        }
        let make = || {
            let rgba = if self.pieces[index].category == MINE {
                canvas::thumbnail(&self.pieces[index].slug)
            } else {
                thumbs.get(index)
            };
            Pixels::from_rgba(
                thumbs::W as u32,
                thumbs::H as u32,
                rgba.unwrap_or_else(|| vec![0; thumbs::W * thumbs::H * 4]),
            )
        };
        made.entry(index).or_insert_with(make).clone()
    }
}

/// Lay the monitors out as they stand on the desk, at the right side of their space.
fn screens() -> Vec<Screen> {
    let list = monitors();
    let edge = |f: fn(&Monitor) -> i32| list.iter().map(f);
    let (left, top) = (edge(|m| m.area.x).min().unwrap_or(0), edge(|m| m.area.y).min().unwrap_or(0));
    let right = edge(|m| m.area.x + m.area.w).max().unwrap_or(1) - left;
    let bottom = edge(|m| m.area.y + m.area.h).max().unwrap_or(1) - top;
    let k = (DESK.0 / right as f32).min(DESK.1 / bottom as f32);
    let start = DESK.0 - right as f32 * k;
    let place = |m: Monitor| {
        // Leave room for a frame and a gap around each picture.
        let at = (start + (m.area.x - left) as f32 * k + 3., (m.area.y - top) as f32 * k + 3.);
        let size = [m.area.w, m.area.h].map(|n| (n as f32 * k - 6.).round().max(1.) as u32);
        Screen { monitor: m, at, view: View::new(size.into()) }
    };
    list.iter().cloned().map(place).collect()
}

/// The hidden window of the wallpaper, or null while it is off.
fn host() -> HWND {
    unsafe { FindWindowW(wide(HOST_CLASS).as_ptr(), null()) }
}

/// Rune does not take the window icon from the exe.
fn set_icon() {
    unsafe {
        let window = FindWindowW(null(), wide(TITLE).as_ptr());
        for (kind, size) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let n = GetSystemMetrics(size);
            let icon = LoadImageW(GetModuleHandleW(null()), ICON, IMAGE_ICON, n, n, LR_DEFAULTCOLOR);
            PostMessageW(window, WM_SETICON, kind as usize, icon as isize);
        }
    }
}

fn minimised() -> bool {
    unsafe {
        let window = FindWindowW(null(), wide(TITLE).as_ptr());
        !window.is_null() && IsIconic(window) != 0
    }
}

/// Two galleries would each keep their own settings and overwrite those of the other.
fn already_open() -> bool {
    unsafe {
        let window = FindWindowW(null(), wide(TITLE).as_ptr());
        if window.is_null() {
            return false;
        }
        ShowWindow(window, if IsIconic(window) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(window);
        true
    }
}

fn main() {
    if env::args().any(|a| a == REOPEN) {
        let open = || unsafe { !FindWindowW(null(), wide(TITLE).as_ptr()).is_null() };
        (0..100).take_while(|_| open()).for_each(|_| std::thread::sleep(Duration::from_millis(50)));
    }
    if already_open() {
        return;
    }
    config::migrate();
    let mut spec = AppSpec::new(TITLE, WINDOW, State::new, pages::view);
    (spec.families, spec.fonts, spec.min_size) = (("Archivo, Segoe UI", "Consolas"), FONTS, Some(SMALLEST));
    let app = App::new(spec);
    let handle = app.handle();
    let ui = handle.clone();
    handle.update(move |s, _| s.handle = Some(ui));
    std::thread::spawn(move || {
        let changed = |file| std::fs::metadata(file).and_then(|m| m.modified()).ok();
        let look = || (changed(config::config_path()), changed(update::path()), !host().is_null());
        let mut last = look();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let now = look();
            if now != last {
                last = now;
                handle.update(|s: &mut State, _| {
                    s.sync();
                    s.running = !host().is_null();
                    s.update = Report::load();
                });
            }
        }
    });
    app.cpu_first(CpuFirst::Only)
        .color_scheme(ColorScheme::Dark)
        .titlebar(Titlebar::new(pages::BAR).controls(false))
        .on_window(|_| set_icon())
        .run();
}
