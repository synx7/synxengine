//! Shows the chosen piece on one drawn monitor: its thumbnail at once, the first seconds of the
//! recording as soon as they exist, then the full loop. It reads the same reels as the wallpaper,
//! so a piece that was previewed starts at once when it is set.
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
    /// Monitor size in pixels, and the size of its picture in the window.
    pub monitor: (u32, u32),
    pub view: (u32, u32),
    pub fit: Fit,
    pub style: Style,
    pub max_fps: u32,
}

pub fn run(jobs: Receiver<Job>, out: Pixels, mut thumbs: Thumbs, hidden: impl Fn() -> bool) {
    let Ok(mut job) = jobs.recv() else { return };
    loop {
        // Only the newest choice matters when several came in.
        while let Ok(newer) = jobs.try_recv() {
            job = newer;
        }
        if let Some(rgba) = thumbs.get(job.index) {
            out.set(job.view.0, job.view.1, cover(&rgba, job.view));
        }
        match show(&job, &jobs, &out, &hidden) {
            Some(newer) => job = newer,
            None => return,
        }
    }
}

/// Play one job until the next one arrives.
fn show(job: &Job, jobs: &Receiver<Job>, out: &Pixels, hidden: &impl Fn() -> bool) -> Option<Job> {
    let path = reel_path(&job.piece, job.monitor.0, job.monitor.1, job.fit, &job.style, job.max_fps);
    let early = early_path(&path);
    let mut film = read(&path).map(|r| Film::new(r, job, 0));
    let mut child = if film.is_none() { record(job) } else { None };
    loop {
        let wait = film.as_ref().map_or(POLL, |f| Duration::from_millis(1000 / u64::from(f.reel.fps)));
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
            && !hidden()
        {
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

/// Scale a thumbnail to fill `view`, cropping what does not fit.
fn cover(rgba: &[u8], view: (u32, u32)) -> Vec<u8> {
    let (w, h) = (view.0 as f32, view.1 as f32);
    let (tw, th) = (thumbs::W as f32, thumbs::H as f32);
    let k = (tw / w).min(th / h);
    let mut out = Vec::with_capacity((view.0 * view.1 * 4) as usize);
    for y in 0..view.1 {
        for x in 0..view.0 {
            let sx = ((tw - w * k) / 2.0 + (x as f32 + 0.5) * k).min(tw - 1.0) as usize;
            let sy = ((th - h * k) / 2.0 + (y as f32 + 0.5) * k).min(th - 1.0) as usize;
            out.extend(&rgba[(sy * thumbs::W + sx) * 4..][..4]);
        }
    }
    out
}

struct Film {
    reel: Reel,
    raster: Raster,
    cells: Vec<u16>,
    at: usize,
    frame: u32,
    changed: Vec<usize>,
    /// Pixels per monitor pixel, and the size of a drawn cell.
    zoom: f32,
    cell: [usize; 2],
    tile: Vec<u32>,
    view: (isize, isize),
    rgba: Vec<u8>,
}

impl Film {
    fn new(reel: Reel, job: &Job, frame: u32) -> Film {
        let zoom = job.view.0 as f32 / job.monitor.0 as f32;
        let cell = reel.cell.map(|c| (c as f32 * zoom).ceil().max(1.0) as u32);
        let mut f = Film {
            raster: Raster::new(&reel.tiles, cell),
            cells: reel.first.clone(),
            at: 0,
            frame: 0,
            changed: Vec::new(),
            zoom,
            cell: cell.map(|c| c as usize),
            tile: vec![0; (cell[0] * cell[1]) as usize],
            view: (job.view.0 as isize, job.view.1 as isize),
            rgba: [(BG >> 16) as u8, (BG >> 8) as u8, BG as u8, 255].repeat((job.view.0 * job.view.1) as usize),
            reel,
        };
        for _ in 0..if frame < f.reel.frames { frame } else { 0 } {
            f.advance();
        }
        (0..f.cells.len()).for_each(|i| f.draw(i));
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
        self.changed = changed;
    }

    fn draw(&mut self, i: usize) {
        let cols = self.reel.cols as usize;
        let place = |axis: usize, n: usize| {
            let cell = self.reel.cell[axis] as f32;
            ((self.reel.origin[axis] as f32 + n as f32 * cell) * self.zoom).round() as isize
        };
        let (left, top) = (place(0, i % cols), place(1, i / cols));
        self.raster.block(&self.cells[i..=i], 1, (1, 1), &mut self.tile);
        for (n, p) in self.tile.iter().enumerate() {
            let (x, y) = (left + (n % self.cell[0]) as isize, top + (n / self.cell[0]) as isize);
            if (0..self.view.0).contains(&x) && (0..self.view.1).contains(&y) {
                let at = (y * self.view.0 + x) as usize * 4;
                self.rgba[at..at + 3].copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
            }
        }
    }
}
