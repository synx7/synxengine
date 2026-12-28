//! The wallpaper gallery, built with Rune. It runs only while it is open. Pick a picture, see it
//! move on a drawing of your own monitors, and set it. The look follows yusatweaks.com and the
//! controls devl.dev.
#![windows_subsystem = "windows"]
mod backdrop;
mod canvas;
mod editor;
mod liquid;
mod photo;
mod preview;

use common::{
    BG, HOST_CLASS, ICON, MSG_RELOAD, autostart,
    config::{self, Config, Fit},
    monitor::{Monitor, monitors, wide},
    project,
    style::{Look, Style, clean_chars},
    thumbs::{self, Thumbs},
};
use liquid::{LABEL, MONO, ROUND, Range, Theme, button, glass, metal, segments, slider, switch, theme};
use preview::Job;
use rune::{
    App, AppSpec, Color, ColorScheme, CpuFirst, Cx, El, Family, Gradient, Pixels, ScrollSpec, TextEdit, TextStyle,
    WindowOptions, col, el, row, text, text_input,
};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    env,
    process::Command,
    ptr::null,
    rc::Rc,
    sync::mpsc::{Sender, channel},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{Input::KeyboardAndMouse::GetDoubleClickTime, WindowsAndMessaging::*},
};

static INDEX: &str = include_str!("../../../assets/index.tsv");
static THUMBS: &[u8] = include_bytes!("../../../assets/thumbs.bin");
static LOGO_RGBA: &[u8] = include_bytes!("../../../assets/logo.bin");
const LOGO: (u32, u32) = (64, 48);
static FONTS: &[&[u8]] = &[
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
    include_bytes!("../fonts/GeistMono-Regular.ttf"),
    include_bytes!("../fonts/ArchivoExpanded.ttf"),
];
const TITLE: &str = "synxengine";
const WINDOW: (f32, f32) = (1120.0, 760.0);
const HEADER: f32 = 64.0;
const SIDE: f32 = 360.0;
/// Gallery cards: columns, picture size, and the height of a row with its caption.
const COLUMNS: usize = 3;
const CARD: (f32, f32) = (224.0, 126.0);
const CARD_ROW: f32 = 172.0;
/// Categories that show before "More" is pressed.
const SHOWN: usize = 4;
/// The category of pieces the user marked.
const FAVORITES: &str = "Favourites";
const MINE: &str = "My art";
const GALLERY: usize = 0;
const CREATE: usize = 1;
const SETTINGS: usize = 2;
/// Minutes between pieces, and their names.
const CHANGES: [(u32, &str); 4] = [(0, "Off"), (15, "15 min"), (60, "1 hour"), (1440, "1 day")];
/// The space for the drawn monitors.
const DESK: (f32, f32) = (SIDE - 36.0, 206.0);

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

/// One of the user's monitors, drawn in the side panel.
struct Screen {
    monitor: Monitor,
    /// Position and size in the drawing.
    at: (f32, f32),
    size: (f32, f32),
    picture: Pixels,
    jobs: Sender<Option<Job>>,
    job: Option<Job>,
}

struct State {
    pieces: Vec<Piece>,
    /// Name and size of each category, largest first.
    categories: Vec<(&'static str, usize)>,
    category: Option<&'static str>,
    /// Every category shows, not only the first few.
    all_categories: bool,
    screens: Vec<Screen>,
    /// The monitor being changed, or none for all of them.
    target: Option<usize>,
    query: TextEdit,
    /// The picture clicked last, to tell a double click.
    clicked: Option<(usize, Instant)>,
    page: usize,
    editor: Option<Box<editor::Editor>>,
    handle: Option<rune::AppHandle<State>>,
    deleting: Option<String>,
    project_error: Option<&'static str>,
    /// The side panel shows the finer settings of the look.
    adjusting: bool,
    /// The user's own characters, as typed.
    chars: TextEdit,
    /// The slider that is held.
    held: Option<&'static str>,
    autostart: bool,
    /// What the wallpaper shows, and what is chosen here.
    saved: Config,
    draft: Config,
    backdrop: Pixels,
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
            screens: screens(),
            target: None,
            query: TextEdit::default(),
            clicked: None,
            page: GALLERY,
            editor: None,
            handle: None,
            deleting: None,
            project_error: None,
            adjusting: false,
            chars: TextEdit::new(saved.style.chars.as_str()),
            held: None,
            autostart: autostart::is_on(),
            draft: saved.clone(),
            saved,
            backdrop: backdrop::paint(WINDOW.0 as usize, WINDOW.1 as usize, HEADER, 112.0),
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

    /// Play the draft on the drawn monitors, where it changed.
    fn preview(&mut self) {
        if self.page != GALLERY {
            return;
        }
        for i in 0..self.screens.len() {
            let piece = self.slug_on(Some(i)).to_string();
            let index = self.piece(&piece).unwrap_or(0);
            let s = &mut self.screens[i];
            let job = Job {
                piece,
                index,
                monitor: (s.monitor.area.w as u32, s.monitor.area.h as u32),
                view: (s.size.0 as u32, s.size.1 as u32),
                fit: self.draft.fit,
                style: if project::is_project(&self.pieces[index].slug) {
                    Style::default()
                } else {
                    self.draft.style.clone()
                },
                max_fps: self.draft.max_fps,
            };
            if s.job.as_ref() != Some(&job) {
                s.job = Some(job.clone());
                _ = s.jobs.send(Some(job));
            }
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

    fn apply(&mut self) {
        self.sync();
        self.saved = self.draft.clone();
        self.save();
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
        if self.saved.save().is_err() {
            return;
        }
        // SAFETY: plain window messages. A missing window is a null handle, which is checked.
        let sent = unsafe {
            let host = FindWindowW(wide(HOST_CLASS).as_ptr(), null());
            !host.is_null() && PostMessageW(host, MSG_RELOAD, 0, 0) != 0
        };
        if !sent && let Ok(exe) = env::current_exe() {
            _ = Command::new(exe.with_file_name("synxengine.exe")).spawn();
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

/// Lay the monitors out as they stand on the desk, and start a player for each.
fn screens() -> Vec<Screen> {
    let list = monitors();
    let edge = |f: fn(&Monitor) -> i32| list.iter().map(f);
    let (left, top) = (edge(|m| m.area.x).min().unwrap_or(0), edge(|m| m.area.y).min().unwrap_or(0));
    let right = edge(|m| m.area.x + m.area.w).max().unwrap_or(1) - left;
    let bottom = edge(|m| m.area.y + m.area.h).max().unwrap_or(1) - top;
    let k = (DESK.0 / right as f32).min(DESK.1 / bottom as f32);
    let start = ((DESK.0 - right as f32 * k) / 2.0, (DESK.1 - bottom as f32 * k) / 2.0);
    let place = |m: Monitor| {
        let picture = Pixels::new();
        let (jobs, inbox) = channel();
        let out = picture.clone();
        std::thread::spawn(move || preview::run(inbox, out, Thumbs::new(THUMBS), minimised));
        // Leave room for a frame and a gap around each picture.
        let at = (start.0 + (m.area.x - left) as f32 * k + 5.0, start.1 + (m.area.y - top) as f32 * k + 5.0);
        let size = ((m.area.w as f32 * k - 10.0).round(), (m.area.h as f32 * k - 10.0).round());
        Screen { monitor: m, at, size, picture, jobs, job: None }
    };
    list.iter().cloned().map(place).collect()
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

fn title(size: f32) -> TextStyle {
    TextStyle::new(size, 600.0).tracking(size * -0.035)
}

fn body(size: f32) -> TextStyle {
    TextStyle::new(size, 500.0).tracking(size * -0.02)
}

fn header(s: &State, t: Theme) -> El {
    // The glass S is the first letter of the name. Font and sizes are those of synxclip.
    let mark = el().size(29.0, 29.0 * LOGO.1 as f32 / LOGO.0 as f32).pixels(&s.logo);
    let letters = TextStyle::new(20.5, 500.0).family(Family::Named("Archivo Expanded")).tracking(-0.45);
    let word = text("ynxengine").font(letters).color(t.fg);
    let logo = row().gap(2.0).center_y().label(TITLE).child(mark).child(word);
    let tabs = ["Gallery", "Create", "Settings"].map(String::from);
    let tabs = segments("tabs", "Page", &tabs, s.page, t, State::page);
    let search = row().w(240.0).h(38.0).px(14.0).center_y().radius(12.0).fill(t.soft).border(1.0, t.line).child(
        text_input(&s.query, body(14.0))
            .key("query")
            .label("Search wallpapers")
            .single_line()
            .grow(1.0)
            .color(t.fg)
            .placeholder("Search wallpapers", t.faint)
            .on_edit(|s: &mut State| &mut s.query),
    );
    let side = || row().w(300.0).center_y();
    let right = if s.page != GALLERY { side() } else { side().justify_end().child(search) };
    row().w_full().h(HEADER).px(20.0).center_y().justify_between().child(side().child(logo)).child(tabs).child(right)
}

fn categories(s: &State, t: Theme) -> El {
    let chip = |name: Option<&'static str>, count: usize| {
        let on = s.category == name;
        let label = name.unwrap_or("All");
        row()
            .key(label)
            .role("tab")
            .label(label)
            .checked(on)
            .focusable(true)
            .focus_ring(2.0, 0.0, t.tint)
            .h(32.0)
            .px(12.0)
            .gap(6.0)
            .center_y()
            .radius(ROUND)
            .fill(if on { t.primary[1].alpha(0.28) } else { Color::TRANSPARENT })
            .hover(t.soft)
            .on_press(move |s: &mut State| (s.category, s.all_categories) = (name, false))
            .child(text(label).font(LABEL).color(if on { t.fg } else { t.muted }))
            .child(text(count.to_string()).font(MONO).color(if on { t.tint } else { t.faint }))
    };
    // Nothing here scrolls sideways, because a mouse wheel cannot. Closed, one line holds the
    // largest categories and always the chosen one.
    let count = s.pieces.iter().filter(|p| p.category == MINE).count();
    let shown = SHOWN - usize::from(count > 0);
    let mut names = s.categories.clone();
    if !s.all_categories {
        if let Some(at) = names.iter().position(|c| Some(c.0) == s.category)
            && at >= shown
        {
            names.swap(at, shown - 1);
        }
        names.truncate(shown);
    }
    let more = row()
        .key("more")
        .role("button")
        .label("All categories")
        .checked(s.all_categories)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.tint)
        .h(32.0)
        .px(12.0)
        .center()
        .radius(ROUND)
        .border(1.0, t.line)
        .hover(t.soft)
        .on_press(|s: &mut State| s.all_categories = !s.all_categories)
        .child(text(if s.all_categories { "Less" } else { "More" }).font(LABEL).color(t.fg));
    let first = row().w_full().flex_wrap().gap(4.0).child(chip(None, s.pieces.len()));
    let first = first.child(chip(Some(FAVORITES), s.saved.favorites.len()));
    let first = if count > 0 { first.child(chip(Some(MINE), count)) } else { first };
    let chips = names.into_iter().fold(first, |r, (name, n)| r.child(chip(Some(name), n)));
    chips.child(more)
}

/// How wallpapers are drawn: halftone dots, characters, digits and so on.
fn looks(s: &State, t: Theme) -> El {
    let chip = |look: Look| {
        let on = s.draft.style.look == look && s.draft.style.chars.is_empty();
        let (label, sample, key) = look.names();
        let mut chip = row()
            .key(key)
            .role("radio")
            .label(label)
            .checked(on)
            .focusable(true)
            .focus_ring(2.0, 0.0, t.tint)
            .h(32.0)
            .px(12.0)
            .gap(7.0)
            .center_y()
            .radius(10.0)
            .fill(if on { t.primary[1].alpha(0.28) } else { t.soft })
            .hover(t.soft)
            .on_press(move |s: &mut State| {
                s.chars = TextEdit::default();
                s.restyle(|style| (style.look, style.chars) = (look, String::new()));
            });
        if !sample.is_empty() {
            chip = chip.child(text(sample).font(MONO).color(if on { t.tint } else { t.faint }));
        }
        chip.child(text(label).font(LABEL).color(if on { t.fg } else { t.muted }))
    };
    let adjust = row()
        .key("adjust")
        .role("button")
        .label("Adjust the look")
        .checked(s.adjusting)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.tint)
        .h(32.0)
        .px(12.0)
        .center()
        .radius(10.0)
        .fill(if s.adjusting { t.primary[1].alpha(0.28) } else { Color::TRANSPARENT })
        .border(1.0, t.line)
        .hover(t.soft)
        .on_press(|s: &mut State| s.adjusting = !s.adjusting)
        .child(text("Adjust").font(LABEL).color(t.fg));
    Look::ALL.into_iter().fold(row().w_full().flex_wrap().gap(6.0), |r, l| r.child(chip(l))).child(adjust)
}

/// The finer settings of the look, in the side panel.
fn adjustments(s: &State, t: Theme) -> El {
    let style = &s.draft.style;
    let line = |name: &'static str, control: El| {
        let label = text(name).font(body(13.0)).color(t.muted);
        row().w_full().h(36.0).center_y().justify_between().child(label).child(control)
    };
    let amount = |key: &'static str, name: &'static str, value: u32, range: Range, set: fn(&mut Style, u32)| {
        let held = s.held == Some(key);
        let control = slider(key, name, value, range, held, t, move |s: &mut State, v, held| {
            s.held = held.then_some(key);
            set(&mut s.draft.style, v);
            if !held {
                s.restyle(|style| set(style, v));
            }
        });
        let number = row().w(38.0).justify_end().child(text(format!("{value}%")).font(MONO).color(t.faint));
        line(name, row().center_y().gap(8.0).child(control).child(number))
    };
    let speeds = [50, 100, 200];
    let speed = speeds.iter().position(|&v| v == style.speed).unwrap_or(1);
    let names = ["0.5x", "1x", "2x"].map(String::from);
    let chars = row().w(150.0).h(34.0).px(12.0).center_y().radius(10.0).fill(t.soft).border(1.0, t.line).child(
        text_input(&s.chars, TextStyle::new(13.0, 400.0).mono())
            .key("chars")
            .label("Your own characters")
            .single_line()
            .grow(1.0)
            .color(t.fg)
            .placeholder(".oO@", t.faint)
            .on_edit(|s: &mut State| &mut s.chars)
            .on_input_change(|s: &mut State, _| {
                let chars = clean_chars(&s.chars.text);
                s.restyle(|style| style.chars = chars.clone());
            }),
    );
    let reset = row()
        .key("reset")
        .role("button")
        .label("Reset the look")
        .focusable(true)
        .hover(t.soft)
        .radius(6.0)
        .px(6.0)
        .on_press(|s: &mut State| {
            s.chars = TextEdit::default();
            s.restyle(|style| *style = Style::default());
        })
        .child(text("Reset").font(body(13.0)).color(t.tint));
    col()
        .w_full()
        .gap(2.0)
        .child(
            row()
                .w_full()
                .justify_between()
                .center_y()
                .child(text("Adjust the look").font(title(18.0)).color(t.fg))
                .child(reset),
        )
        .child(el().h(6.0))
        .child(amount(
            "contrast",
            "Contrast",
            style.contrast,
            Range { min: 0, max: 100, step: 5, width: 150.0 },
            |s, v| s.contrast = v,
        ))
        .child(amount("dot", "Dot size", style.dot_size, Range { min: 15, max: 140, step: 5, width: 150.0 }, |s, v| {
            s.dot_size = v
        }))
        .child(amount(
            "density",
            "Density",
            style.density,
            Range { min: 50, max: 300, step: 10, width: 150.0 },
            |s, v| s.density = v,
        ))
        .child(line("Your characters", chars))
        .child(line(
            "One colour",
            switch("mono", "One colour", style.one_color, t, |s: &mut State| s.restyle(|x| x.one_color = !x.one_color)),
        ))
        .child(line(
            "Redraw text too",
            switch("text", "Redraw text too", style.restyle_text, t, |s: &mut State| {
                s.restyle(|x| x.restyle_text = !x.restyle_text);
            }),
        ))
        .child(el().h(4.0))
        .child(line(
            "Speed",
            segments("speed", "Speed", &names, speed, t, move |s: &mut State, i| s.restyle(|x| x.speed = speeds[i])),
        ))
}

fn card(s: &State, index: usize, t: Theme) -> El {
    let p = &s.pieces[index];
    let slug = p.slug.as_ref();
    let chosen = s.slug_on(s.target) == slug;
    let live = s.saved.piece == slug || s.saved.monitors.values().any(|v| v == slug);
    let ring = if chosen { t.primary[0] } else { t.line };
    let frame = el()
        .size(CARD.0, CARD.1)
        .absolute(0.0, 0.0)
        .radius(12.0)
        .border(if chosen { 2.5 } else { 1.0 }, ring)
        .hover(t.fg.alpha(0.08));
    let mut picture = el().size(CARD.0, CARD.1).radius(12.0).pixels(&s.thumb(index)).child(frame);
    if live {
        let badge = row().absolute(8.0, 8.0).h(22.0).px(9.0).center().radius(ROUND).fill(t.on_primary.alpha(0.86));
        picture = picture.child(badge.child(text("On your desktop").font(body(11.0)).color(t.primary[0])));
    }
    let marked = s.saved.favorites.iter().any(|f| f == slug);
    let heart = row()
        .key("heart")
        .role("button")
        .label("Favourite")
        .checked(marked)
        .focusable(true)
        .focus_ring(2.0, 0.0, t.tint)
        .absolute(CARD.0 - 36.0, 6.0)
        .size(30.0, 30.0)
        .center()
        .radius(ROUND)
        .fill(t.on_primary.alpha(if marked { 0.86 } else { 0.5 }))
        .hover(t.line)
        .on_press(move |s: &mut State| s.mark(&s.pieces[index].slug.clone()))
        .child(text(if marked { "\u{2665}" } else { "\u{2661}" }).font(TextStyle::new(17.0, 400.0)).color(if marked {
            t.primary[0]
        } else {
            t.muted
        }));
    let picture = picture.child(heart);
    col()
        .key(p.slug.to_string())
        .role("button")
        .label(p.name.to_string())
        .checked(chosen)
        .focusable(true)
        .focus_ring(2.0, 2.0, t.tint)
        .w(CARD.0)
        .gap(9.0)
        .on_press(move |s: &mut State| s.click(index))
        .child(picture)
        .child(text(p.name.to_string()).font(body(13.0)).color(if chosen { t.fg } else { t.muted }).truncate())
}

fn gallery(s: &State, t: Theme) -> El {
    let found = Rc::new(s.found());
    let empty = found.is_empty();
    let keys = found.clone();
    let rows = col().key("rows").w_full().virtual_rows(
        found.len().div_ceil(COLUMNS),
        CARD_ROW,
        move |s: &State, i| s.pieces[keys[i * COLUMNS]].slug.to_string().into(),
        move |s: &State, i| {
            let line = found.iter().skip(i * COLUMNS).take(COLUMNS);
            line.fold(row().h(CARD_ROW).pt(3.0).px(3.0).gap(8.0), |r, &p| r.child(card(s, p, t)))
        },
    );
    let nothing = if s.category == Some(FAVORITES) && s.query.text.is_empty() {
        "Press the heart on a picture to keep it here."
    } else {
        "No wallpaper matches that search."
    };
    let grid = if empty {
        el().w_full().grow(1.0).center().child(text(nothing).font(body(14.0)).color(t.faint))
    } else {
        col().key("grid").w_full().scroll(ScrollSpec::default()).grow(1.0).min_h(0.0).child(rows)
    };
    let mut list = col().grow(1.0).h_full().gap(10.0).child(categories(s, t));
    if s.category != Some(MINE) && !project::is_project(s.slug_on(s.target)) {
        list = list.child(looks(s, t))
    }
    list.child(grid)
}

/// The user's monitors as they stand, each playing what it would show. Press one to change it.
fn desk(s: &State, t: Theme) -> El {
    let mut desk = el().size(DESK.0, DESK.1);
    for (i, screen) in s.screens.iter().enumerate() {
        let (w, h) = screen.size;
        let on = s.target.is_none_or(|n| n == i);
        let number = row()
            .absolute(9.0, 9.0)
            .size(18.0, 18.0)
            .center()
            .radius(6.0)
            .fill(t.on_primary.alpha(0.8))
            .child(text((i + 1).to_string()).font(body(11.0)).color(t.fg));
        desk = desk.child(
            el().key(format!("screen-{i}"))
                .role("button")
                .label(format!("Monitor {}", i + 1))
                .focusable(true)
                .size(w + 6.0, h + 6.0)
                .absolute(screen.at.0 - 3.0, screen.at.1 - 3.0)
                .radius(8.0)
                .fill(Color::srgb(BG))
                .border(2.0, if on { t.primary[1] } else { t.track })
                .on_press(move |s: &mut State| s.target = Some(i))
                .child(el().size(w, h).absolute(3.0, 3.0).radius(5.0).pixels(&screen.picture))
                .child(number),
        );
    }
    desk
}

fn panel(s: &State, t: Theme) -> El {
    let mut side = glass(18.0, t).w(SIDE).h_full().padding(18.0).gap(16.0).child(desk(s, t));
    let Some(p) = s.piece(s.slug_on(s.target)).map(|i| &s.pieces[i]) else { return side };
    if s.screens.len() > 1 && (!s.adjusting || p.category == MINE) {
        let mut names = vec!["All monitors".to_string()];
        names.extend((1..=s.screens.len()).map(|n| n.to_string()));
        let target = s.target.map_or(0, |i| i + 1);
        let pick = segments("target", "Show on", &names, target, t, |s: &mut State, i| s.target = i.checked_sub(1));
        side = side.child(row().w_full().justify_center().child(pick));
    }
    let name = text(p.name.to_string())
        .font(title(24.0))
        .color(t.fg)
        .text_gradient(Gradient::vertical(Color::srgb(0xffffff), Color::srgb(0xc8bfc4)));
    let words = col()
        .w_full()
        .gap(8.0)
        .child(name)
        .child(text(p.category).font(MONO).color(t.tint))
        .child(text(p.note).font(body(13.0).lh(19.0)).color(t.muted).w(DESK.0).max_lines(4));
    let set = if s.draft == s.saved {
        row()
            .key("set")
            .w_full()
            .h(48.0)
            .center()
            .radius(16.0)
            .border(1.0, t.line)
            .child(text("On your desktop").font(body(15.0)).color(t.tint))
    } else {
        metal("set", "Set as wallpaper", t, State::apply).w_full().justify_between()
    };
    if p.category == MINE {
        side = side.child(words).child(el().grow(1.));
        if let Some(error) = s.project_error {
            side = side.child(text(error).font(body(13.)).color(t.tint))
        }
        return side.child(editor::actions(s, t)).child(set);
    }
    if s.adjusting {
        return side.child(adjustments(s, t)).child(el().grow(1.0)).child(set);
    }
    side.child(words)
        .child(el().grow(1.0))
        .child(set)
        .child(button("surprise", "Surprise me", t, State::surprise).w_full().justify_center())
}

/// One setting: what it does in plain words, and its control.
fn setting(name: &'static str, about: &'static str, control: El, t: Theme) -> El {
    let words = col()
        .gap(5.0)
        .child(text(name).font(body(15.0)).color(t.fg))
        .child(text(about).font(body(13.0)).color(t.faint));
    let line = row().w_full().h(74.0).px(24.0).center_y().justify_between();
    glass(16.0, t).w_full().child(line.child(words).child(control))
}

fn settings(s: &State, t: Theme) -> El {
    let names = ["Auto", "Fill", "Whole"].map(String::from);
    let chosen = Fit::ALL.iter().position(|&f| f == s.saved.fit).unwrap_or(0);
    let fit = segments("fit", "Picture fit", &names, chosen, t, |s: &mut State, i| {
        s.change(|c| c.fit = Fit::ALL[i]);
    });
    let range = Range { min: 5, max: 30, step: 5, width: 200.0 };
    let rate = s.draft.max_fps;
    let fps = slider("fps", "Frames per second", rate, range, s.held == Some("fps"), t, |s: &mut State, v, held| {
        (s.draft.max_fps, s.held) = (v, held.then_some("fps"));
        if !held {
            s.change(|c| c.max_fps = v);
        }
    });
    let fps = row().center_y().gap(14.0).child(text(rate.to_string()).font(LABEL).color(t.fg)).child(fps);
    let battery = switch("battery", "Pause on battery", s.saved.pause_on_battery, t, |s: &mut State| {
        let on = !s.saved.pause_on_battery;
        s.change(|c| c.pause_on_battery = on);
    });
    let start = switch("autostart", "Start with Windows", s.autostart, t, |s: &mut State| {
        autostart::set(!s.autostart);
        s.autostart = autostart::is_on();
    });
    let names = CHANGES.map(|c| c.1.to_string());
    let chosen = CHANGES.iter().position(|c| c.0 == s.saved.change_every).unwrap_or(0);
    let every = segments("change", "Change the wallpaper", &names, chosen, t, |s: &mut State, i| {
        s.change(|c| c.change_every = CHANGES[i].0);
    });
    let from = switch("only", "Only favourites", s.saved.only_favorites, t, |s: &mut State| {
        let on = !s.saved.only_favorites;
        s.change(|c| c.only_favorites = on);
    });
    let list = col()
        .w(720.0)
        .gap(10.0)
        .child(text("Settings").font(title(28.0)).color(t.fg))
        .child(el().h(4.0))
        .child(setting(
            "Picture fit",
            "Auto re-arranges scenes for each monitor. Fill crops. Whole adds a border.",
            fit,
            t,
        ))
        .child(setting("Frames per second", "Lower uses less power.", fps, t))
        .child(setting("Change the wallpaper", "Picks another one by itself.", every, t))
        .child(setting("Only favourites", "Changes only between pictures you marked with a heart.", from, t))
        .child(setting("Pause on battery", "Holds the picture still while a laptop is unplugged.", battery, t))
        .child(setting("Start with Windows", "Shows your wallpaper after you sign in.", start, t));
    row().w_full().grow(1.0).pt(28.0).justify_center().child(list)
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let t = theme();
    let page = if s.page == CREATE {
        editor::view(s, t)
    } else if s.page == SETTINGS {
        settings(s, t)
    } else {
        row().w_full().grow(1.0).min_h(0.0).padding(20.0).gap(20.0).child(gallery(s, t)).child(panel(s, t))
    };
    col()
        .w_full()
        .h_full()
        .fill(Color::srgb(0x040003))
        .child(el().size(WINDOW.0, WINDOW.1).absolute(0.0, 0.0).pixels(&s.backdrop))
        .child(header(s, t))
        .child(page)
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
    if already_open() {
        return;
    }
    config::migrate();
    let spec =
        AppSpec { families: ("Inter", "Geist Mono"), fonts: FONTS, ..AppSpec::new(TITLE, WINDOW, State::new, view) };
    let mut options = WindowOptions::default();
    options.resizable = false;
    let app = App::new(spec);
    let handle = app.handle();
    let ui = handle.clone();
    handle.update(move |s, _| s.handle = Some(ui));
    std::thread::spawn(move || {
        let changed = || std::fs::metadata(config::config_path()).and_then(|m| m.modified()).ok();
        let mut last = changed();
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = changed();
            if now != last {
                last = now;
                handle.update_if(|s: &mut State, _| s.sync());
            }
        }
    });
    app.cpu_first(CpuFirst::Only)
        .color_scheme(ColorScheme::Dark)
        .window_options(options)
        .on_window(|_| set_icon())
        .run();
}
