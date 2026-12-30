//! Shows a piece in the window: its thumbnail at once, the first seconds of the recording as soon
//! as they exist, then the full loop. It reads the same reels as the wallpaper, so a piece that was
//! previewed starts at once when it is set.
use crate::ui;
use common::{
    BG,
    config::{Fit, early_path, reel_path},
    raster::Raster,
    reel::{Reel, apply_delta},
    style::Style,
    thumbs::{self, Thumbs},
};
use rune::Pixels;
use std::{
    env, fs,
    ops::Range,
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command},
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const POLL: Duration = Duration::from_millis(25);

#[derive(Clone, PartialEq, Debug)]
pub struct Job {
    pub piece: String,
    /// Place of the piece in the index, for its thumbnail.
    pub index: usize,
    /// Monitor size in pixels, and the size of its picture in the window. A picture of another
    /// shape shows the middle of the monitor.
    pub monitor: (u32, u32),
    pub view: (u32, u32),
    pub fit: Fit,
    pub style: Style,
    pub max_fps: u32,
    /// The large picture, which fades into the page for the words on it.
    pub hero: bool,
    /// It moves. Without this, it stays on one frame.
    pub plays: bool,
}

pub fn run(jobs: Receiver<Option<Job>>, out: Pixels, mut thumbs: Thumbs, hidden: impl Fn() -> bool) {
    let Ok(mut job) = jobs.recv() else { return };
    let mut shown: Option<(String, Style)> = None;
    loop {
        // Only the newest choice matters when several came in.
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        let Some(current) = job else {
            // Let go of the picture while no page shows it.
            out.set(1, 1, vec![0; 4]);
            shown = None;
            let Ok(new) = jobs.recv() else { return };
            job = new;
            continue;
        };
        // Another size of the same picture keeps the old one until the new one is drawn.
        let what = (current.piece.clone(), current.style.clone());
        if shown.as_ref() != Some(&what) {
            let project = common::project::is_project(&current.piece);
            let thumb = if project { super::canvas::thumbnail(&current.piece) } else { thumbs.get(current.index) };
            if let Some(rgba) = thumb {
                out.set(current.view.0, current.view.1, cover(&rgba, &current));
            }
            shown = Some(what);
        }
        match show(&current, &jobs, &out, &hidden) {
            Some(newer) => job = newer,
            None => return,
        }
    }
}

/// Play one job until the next one arrives.
fn show(job: &Job, jobs: &Receiver<Option<Job>>, out: &Pixels, hidden: &impl Fn() -> bool) -> Option<Option<Job>> {
    let path = reel_path(&job.piece, job.monitor.0, job.monitor.1, job.fit, &job.style, job.max_fps);
    let early = early_path(&path);
    let mut film = read(&path).map(|r| Film::new(r, job, 0));
    let mut child = if film.is_none() { record(job) } else { None };
    let mut displayed = false;
    loop {
        let still = film.as_ref().is_none_or(|f| !job.plays || f.reel.deltas.len() == f.reel.frames as usize);
        if child.is_none() && still && (displayed || film.is_none()) {
            // Nothing will change until the next job, so the recording need not stay in memory.
            drop(film);
            return jobs.recv().ok();
        }
        let wait = match &film {
            Some(f) if displayed && !still => Duration::from_millis(1000 / u64::from(f.reel.fps)),
            _ => POLL,
        };
        match jobs.recv_timeout(wait) {
            Err(RecvTimeoutError::Timeout) => {}
            newer => {
                if let Some(mut c) = child {
                    _ = c.kill();
                    _ = c.wait();
                }
                return newer.ok();
            }
        }
        if let Some(c) = &mut child {
            if film.is_none() {
                film = read(&early).map(|r| Film::new(r, job, 0));
            }
            if !matches!(c.try_wait(), Ok(None)) {
                child = None;
                let frame = film.as_ref().map_or(0, |f| f.frame);
                film = read(&path).map(|r| Film::new(r, job, frame)).or(film);
            }
        }
        if let Some(f) = &mut film
            && !(displayed && still)
            && !hidden()
        {
            displayed = true;
            f.step();
            out.set(job.view.0, job.view.1, f.rgba.clone());
        }
    }
}

fn read(path: &Path) -> Option<Reel> {
    Reel::from_bytes(&fs::read(path).ok()?)
}

fn record(job: &Job) -> Option<Child> {
    let exe = env::current_exe().ok()?.with_file_name("synxengine.exe");
    let (w, h, fps) = (job.monitor.0.to_string(), job.monitor.1.to_string(), job.max_fps.to_string());
    let args = ["--record", &job.piece, &w, &h, job.fit.name(), &fps, &job.style.key()];
    Command::new(exe).args(args).creation_flags(CREATE_NO_WINDOW).spawn().ok()
}

/// How much of the picture shows at height `t`, from 0 at the top to 1 at the bottom. It is darker
/// behind the title bar, and gone at the lower edge, where the page goes on.
fn fade(t: f32) -> f32 {
    const STOPS: [(f32, f32); 6] = [(0., 0.12), (0.12, 0.25), (0.36, 1.), (0.52, 0.8), (0.86, 0.14), (1., 0.)];
    let next = STOPS.iter().position(|s| s.0 >= t).unwrap_or(STOPS.len() - 1).max(1);
    let ((a, from), (b, to)) = (STOPS[next - 1], STOPS[next]);
    from + (to - from) * ((t - a) / (b - a)).clamp(0., 1.)
}

/// The fade of each row, in 256ths. Small pictures have none.
fn fades(job: &Job) -> Vec<u32> {
    let h = job.view.1;
    let row = |y: u32| if job.hero { (fade(y as f32 / h.max(2).saturating_sub(1) as f32) * 256.) as u32 } else { 256 };
    (0..h).map(row).collect()
}

/// A pixel between the colour of the page and its own.
fn faded(rgb: u32, share: u32) -> [u8; 3] {
    [16, 8, 0].map(|s| {
        let (from, to) = ((ui::BG >> s) & 255, (rgb >> s) & 255);
        ((from * (256 - share) + to * share) >> 8) as u8
    })
}

/// Scale a thumbnail to fill the view, cropping what does not fit.
fn cover(rgba: &[u8], job: &Job) -> Vec<u8> {
    let (w, h) = (job.view.0 as f32, job.view.1 as f32);
    let (tw, th) = (thumbs::W as f32, thumbs::H as f32);
    let k = (tw / w).min(th / h);
    let fades = fades(job);
    // The two nearest samples along one axis, and how far the pixel is towards the second.
    let near = |at: u32, view: f32, size: usize| {
        let full = size as f32;
        let x = ((full - view * k) / 2.0 + (at as f32 + 0.5) * k - 0.5).clamp(0.0, full - 1.0);
        (x as usize, (x as usize + 1).min(size - 1), x.fract())
    };
    let columns: Vec<_> = (0..job.view.0).map(|x| near(x, w, thumbs::W)).collect();
    let mut out = Vec::with_capacity((job.view.0 * job.view.1 * 4) as usize);
    for y in 0..job.view.1 {
        let (top, low, down) = near(y, h, thumbs::H);
        for &(left, right, across) in &columns {
            let mix = |c: usize| {
                let at = |x: usize, y: usize| f32::from(rgba[(y * thumbs::W + x) * 4 + c]);
                let line = |y| at(left, y) + (at(right, y) - at(left, y)) * across;
                (line(top) + (line(low) - line(top)) * down) as u32
            };
            out.extend(faded(mix(0) << 16 | mix(1) << 8 | mix(2), fades[y as usize]));
            out.push(255);
        }
    }
    out
}

/// Which pixels of the monitor make up each pixel of the view along one axis, and their shares in
/// 256ths.
struct Taps(Vec<(usize, Vec<u32>)>);

impl Taps {
    fn new(view: u32, monitor: u32, zoom: f32) -> Taps {
        let start = (monitor as f32 - view as f32 / zoom) / 2.;
        let tap = |n: u32| {
            let (from, to) = (start + n as f32 / zoom, start + (n + 1) as f32 / zoom);
            let first = from.max(0.) as usize;
            let last = (to.ceil() as usize).clamp(first + 1, monitor as usize);
            let part = |i: usize| (to.min((i + 1) as f32) - from.max(i as f32)).max(0.) * zoom * 256.;
            let mut shares: Vec<u32> = (first..last).map(|i| part(i) as u32).collect();
            // What rounding lost goes to the middle, so that a plain area keeps its colour.
            let (middle, sum) = (shares.len() / 2, shares.iter().sum::<u32>());
            shares[middle] = (shares[middle] + 256).saturating_sub(sum);
            (first, shares)
        };
        Taps((0..view).map(tap).collect())
    }

    /// The pixels of the view that show some of `from..to` on the monitor.
    fn range(&self, from: i32, to: i32) -> Range<usize> {
        let start = self.0.partition_point(|(first, shares)| (first + shares.len()) as i32 <= from);
        let end = self.0.partition_point(|(first, _)| (*first as i32) < to);
        start..end.max(start)
    }
}

/// The wallpaper at full size, and how to make the view from it. Letters stay the letters that the
/// monitor shows, only smaller.
struct Shrink {
    screen: Vec<u32>,
    /// Pixels across, and the row of the monitor that `screen` starts with.
    across: usize,
    top: usize,
    columns: Taps,
    rows: Taps,
}

struct Film {
    reel: Reel,
    raster: Raster,
    cells: Vec<u16>,
    at: usize,
    frame: u32,
    changed: Vec<usize>,
    /// Without it, letters are drawn at the size of the view, which is at least that of the monitor.
    shrink: Option<Shrink>,
    /// Left edge of each column and top edge of each row where cells are drawn, and one more of both.
    columns: Vec<i32>,
    rows: Vec<i32>,
    /// Size of a drawn tile. A cell may be one pixel smaller, because edges are rounded.
    cell: [usize; 2],
    tile: Vec<u32>,
    view: (usize, usize),
    fades: Vec<u32>,
    rgba: Vec<u8>,
}

impl Film {
    fn new(reel: Reel, job: &Job, frame: u32) -> Film {
        let [view, monitor] = [job.view, job.monitor].map(|(w, h)| [w as f32, h as f32]);
        // Pixels per monitor pixel, so that the monitor covers the view.
        let zoom = (view[0] / monitor[0]).max(view[1] / monitor[1]);
        let shrink = (zoom < 1.).then(|| {
            let columns = Taps::new(job.view.0, job.monitor.0, zoom);
            let rows = Taps::new(job.view.1, job.monitor.1, zoom);
            let top = rows.0[0].0;
            let last = &rows.0[rows.0.len() - 1];
            let across = job.monitor.0 as usize;
            Shrink { screen: vec![BG; (last.0 + last.1.len() - top) * across], across, top, columns, rows }
        });
        let scale = if shrink.is_some() { 1. } else { zoom };
        let cell = reel.cell.map(|c| (c as f32 * scale).ceil() as u32);
        let edges = |axis: usize, count: u32| {
            let start = if scale == 1. { 0. } else { (view[axis] - monitor[axis] * zoom) / 2. };
            let start = start + reel.origin[axis] as f32 * scale;
            (0..=count).map(|n| (start + (n * reel.cell[axis]) as f32 * scale).round() as i32).collect()
        };
        let fades = fades(job);
        let mut rgba = Vec::with_capacity((job.view.0 * job.view.1 * 4) as usize);
        for &share in &fades {
            let [r, g, b] = faded(BG, share);
            rgba.extend([r, g, b, 255].repeat(job.view.0 as usize));
        }
        let mut f = Film {
            raster: Raster::new(&reel.tiles, cell),
            cells: reel.first.clone(),
            at: 0,
            frame: 0,
            changed: Vec::new(),
            shrink,
            columns: edges(0, reel.cols),
            rows: edges(1, reel.rows),
            cell: cell.map(|c| c as usize),
            tile: vec![0; (cell[0] * cell[1]) as usize],
            view: (job.view.0 as usize, job.view.1 as usize),
            fades,
            rgba,
            reel,
        };
        for _ in 0..if frame < f.reel.frames { frame } else { 0 } {
            f.advance();
        }
        (0..f.cells.len()).for_each(|i| f.draw(i));
        f.scale(0..f.view.0, 0..f.view.1);
        f
    }

    fn advance(&mut self) {
        self.changed.clear();
        let changed = &mut self.changed;
        _ = apply_delta(&self.reel.deltas, &mut self.at, &mut self.cells, |s, e| changed.extend(s..e));
        self.frame += 1;
        if self.frame == self.reel.frames {
            (self.frame, self.at) = (0, 0);
        }
    }

    fn step(&mut self) {
        self.advance();
        let changed = std::mem::take(&mut self.changed);
        changed.iter().for_each(|&i| self.draw(i));
        // Neighbours share pixels of the view, so take whole runs of cells at once.
        let cols = self.reel.cols as usize;
        for run in changed.chunk_by(|a, b| a + 1 == *b && b % cols != 0) {
            let (Some(shrink), Some(last)) = (&self.shrink, run.last()) else { break };
            let (x, y) = (run[0] % cols, run[0] / cols);
            let across = shrink.columns.range(self.columns[x], self.columns[last % cols + 1]);
            let down = shrink.rows.range(self.rows[y], self.rows[y + 1]);
            self.scale(across, down);
        }
        self.changed = changed;
    }

    /// Draw one cell, at full size when the view is made from that.
    fn draw(&mut self, i: usize) {
        let cols = self.reel.cols as usize;
        let (x, y) = (i % cols, i / cols);
        let (width, top, bottom) = match &self.shrink {
            Some(s) => (s.across, s.top, s.top + s.screen.len() / s.across),
            None => (self.view.0, 0, self.view.1),
        };
        // Stop where the next cell starts, or a cell that changed would leave marks on it.
        let across = self.columns[x].max(0)..self.columns[x + 1].min(width as i32);
        let down = self.rows[y].max(top as i32)..self.rows[y + 1].min(bottom as i32);
        if across.is_empty() || down.is_empty() {
            return;
        }
        self.raster.block(&self.cells[i..=i], 1, (1, 1), &mut self.tile);
        let left = (across.start - self.columns[x]) as usize;
        for to in down {
            let from = (to - self.rows[y]) as usize * self.cell[0] + left;
            let pixels = &self.tile[from..][..across.len()];
            let at = (to as usize - top) * width + across.start as usize;
            match &mut self.shrink {
                Some(s) => s.screen[at..][..pixels.len()].copy_from_slice(pixels),
                None => {
                    for (out, &p) in self.rgba[at * 4..].as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                        out[..3].copy_from_slice(&faded(p, self.fades[to as usize]));
                    }
                }
            }
        }
    }

    /// Make these pixels of the view from the picture at full size, if there is one.
    fn scale(&mut self, across: Range<usize>, down: Range<usize>) {
        let Some(s) = &self.shrink else { return };
        for y in down {
            let (first, shares) = &s.rows.0[y];
            let line = &mut self.rgba[(y * self.view.0 + across.start) * 4..];
            for (out, (left, parts)) in line.as_chunks_mut::<4>().0.iter_mut().zip(&s.columns.0[across.clone()]) {
                let (mut red_blue, mut green) = (0u64, 0u64);
                for (n, down) in shares.iter().enumerate() {
                    let row = &s.screen[(first + n - s.top) * s.across + left..][..parts.len()];
                    for (&p, across) in row.iter().zip(parts) {
                        let share = u64::from(down * across);
                        // Red and blue have 32 bits between them, enough for the sum of all shares.
                        red_blue += (u64::from(p & 0xff0000) << 16 | u64::from(p & 0xff)) * share;
                        green += u64::from(p & 0xff00) * share;
                    }
                }
                let half = |sum: u64, shift: u32| ((sum >> shift) + 0x8000) as u32 >> 16 & 255;
                let p = half(red_blue, 32) << 16 | half(green, 8) << 8 | half(red_blue & 0xffff_ffff, 0);
                out[..3].copy_from_slice(&faded(p, self.fades[y]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use common::{project::Project, thumbs};

    fn job(view: (u32, u32), monitor: (u32, u32), hero: bool) -> Job {
        let style = Style::default();
        Job { piece: String::new(), index: 0, monitor, view, fit: Fit::Auto, style, max_fps: 10, hero, plays: hero }
    }

    /// Drawing only what changed must give the same picture as drawing everything, at sizes where
    /// cells do not fall on whole pixels.
    #[test]
    fn changed_cells_leave_no_marks() {
        for (view, monitor) in [((1277, 331), (1920, 1080)), ((203, 361), (1080, 1920)), ((640, 336), (1080, 1920))] {
            let mut art = Project { motion: 2, ..Project::default() };
            art.style.density = 130;
            let reel = || art.render(monitor.0, monitor.1, Fit::Auto, 10);
            let job = job(view, monitor, true);
            let mut film = Film::new(reel(), &job, 0);
            (0..5).for_each(|_| film.step());
            assert!(!film.changed.is_empty(), "the test needs a moving picture");
            assert!(film.rgba == Film::new(reel(), &job, 5).rgba, "{view:?}");
        }
    }

    #[test]
    fn shares_of_every_pixel_add_up() {
        for (view, monitor, zoom) in [(1280, 1920, 0.6667), (336, 1080, 0.6667), (61, 1080, 0.0565), (1, 1920, 0.5)] {
            for (first, shares) in &Taps::new(view, monitor, zoom).0 {
                assert_eq!(shares.iter().sum::<u32>(), 256);
                assert!(first + shares.len() <= monitor as usize);
            }
        }
        let taps = Taps::new(10, 20, 0.5);
        assert_eq!((taps.range(0, 20), taps.range(3, 5), taps.range(4, 6)), (0..10, 1..3, 2..3));
    }

    /// A plain area must keep its colour, or the shares and shifts are wrong.
    #[test]
    fn shrinking_keeps_colours() {
        for rgb in [0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x123456] {
            let tiles = vec![common::reel::Tile { glyph: 0x2588, rgb }];
            let mut reel = Project::default().render(1920, 1080, Fit::Auto, 0);
            (reel.first, reel.tiles) = (vec![0; reel.first.len()], tiles);
            let film = Film::new(reel, &job((213, 120), (1920, 1080), false), 0);
            let middle = &film.rgba[(60 * 213 + 100) * 4..][..3];
            assert_eq!(middle, [16, 8, 0].map(|s| (rgb >> s) as u8), "{rgb:06x}");
        }
    }

    #[test]
    fn the_large_picture_ends_in_the_colour_of_the_page() {
        let white = vec![255; thumbs::W * thumbs::H * 4];
        let page = [16, 8, 0].map(|s| (ui::BG >> s) as u8);
        let out = cover(&white, &job((64, 40), (1920, 1080), true));
        assert_eq!((out.len(), &out[out.len() - 4..][..3]), (64 * 40 * 4, &page[..]));
        assert!(out[14 * 64 * 4] > 240);
        assert!(cover(&white, &job((64, 40), (1920, 1080), false)).iter().all(|&v| v >= 254));
    }
}
