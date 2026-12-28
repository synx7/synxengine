//! One wallpaper window. It keeps the reel and one tile number per cell, never a full picture:
//! changed cells are drawn into a small shared buffer and copied straight to the window.
use crate::desktop::Layer;
use common::{
    BG,
    config::early_path,
    monitor::{Area, Monitor, area},
    raster::{Raster, bitmap_info},
    reel::{Reel, apply_delta},
};
use std::{
    path::{Path, PathBuf},
    ptr::null_mut,
    time::Instant,
};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
use windows_sys::w;

pub const CLASS: *const u16 = w!("synxengine-view");
const FRAME: usize = 1;

struct Film {
    path: PathBuf,
    reel: Reel,
    raster: Raster,
    cells: Vec<u16>,
    /// Position in `reel.deltas`, and the frame it belongs to.
    at: usize,
    frame: u32,
    /// Playback clock: frames shown since `since`.
    since: Instant,
    shown: u32,
}

pub struct Player {
    pub hwnd: HWND,
    pub monitor: Monitor,
    /// Not behind another window, as far as is known.
    pub visible: bool,
    film: Option<Film>,
    running: bool,
}

impl Player {
    pub fn open(monitor: Monitor, layer: &Layer) -> Option<Player> {
        let Area { x, y, w, h } = monitor.area;
        unsafe {
            let ex = WS_EX_NOACTIVATE | if layer.layered { WS_EX_LAYERED } else { 0 };
            let mut p = POINT { x, y };
            ScreenToClient(layer.parent, &mut p);
            let hwnd = CreateWindowExW(
                ex,
                CLASS,
                null_mut(),
                WS_CHILD,
                p.x,
                p.y,
                w,
                h,
                layer.parent,
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if hwnd.is_null() {
                return None;
            }
            if layer.layered {
                SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            }
            if !layer.below.is_null() {
                SetWindowPos(hwnd, layer.below, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            Some(Player { hwnd, monitor, visible: false, film: None, running: false })
        }
    }

    /// Move the window back onto its monitor. Explorer shifts the desktop while a game changes the
    /// screen resolution.
    pub fn settle(&self) {
        let Area { x, y, w, h } = self.monitor.area;
        unsafe {
            let mut r = std::mem::zeroed();
            if GetWindowRect(self.hwnd, &mut r) != 0 && area(&r) != self.monitor.area {
                let mut p = POINT { x, y };
                ScreenToClient(GetParent(self.hwnd), &mut p);
                SetWindowPos(self.hwnd, null_mut(), p.x, p.y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                InvalidateRect(self.hwnd, null_mut(), 0);
            }
        }
    }

    pub fn shows(&self, path: &Path) -> bool {
        self.film.as_ref().is_some_and(|f| f.path == path)
    }

    /// Switch to another recording. The old one plays until this call. The full version of an
    /// early loop takes over at the frame that shows.
    pub fn show(&mut self, path: PathBuf, mut reel: Reel) {
        let raster = Raster::new(&std::mem::take(&mut reel.tiles), reel.cell);
        // The deltas loop back to frame 0, so the first frame itself is not needed again.
        let mut cells = std::mem::take(&mut reel.first);
        let old = self.film.as_ref().filter(|f| f.path == early_path(&path)).map_or(0, |f| f.frame);
        let (mut at, frame) = (0, if old < reel.frames { old } else { 0 });
        for _ in 0..frame {
            _ = apply_delta(&reel.deltas, &mut at, &mut cells, |_, _| ());
        }
        self.film = Some(Film { path, reel, raster, cells, at, frame, since: Instant::now(), shown: 0 });
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNA);
            InvalidateRect(self.hwnd, null_mut(), 0);
        }
        if self.running {
            self.run(false);
            self.run(true);
        }
    }

    /// Start or stop the frame timer. A stopped player costs nothing.
    pub fn run(&mut self, on: bool) {
        if self.running == on {
            return;
        }
        self.running = on;
        unsafe {
            match &mut self.film {
                // A piece that never changes has one empty delta per frame, and needs no timer.
                Some(f) if on && f.reel.deltas.len() > f.reel.frames as usize => {
                    (f.since, f.shown) = (Instant::now(), 0);
                    SetCoalescableTimer(self.hwnd, FRAME, 1000 / f.reel.fps, None, 8);
                }
                _ => _ = KillTimer(self.hwnd, FRAME),
            }
        }
    }

    /// Advance to the frame that is due and draw what changed.
    pub fn tick(&mut self, strip: &mut Vec<u32>) {
        let Some(f) = &mut self.film else { return };
        let due = (f.since.elapsed().as_secs_f64() * f64::from(f.reel.fps)) as u32;
        let steps = (due - f.shown.min(due)).min(4);
        // After a stall, carry on from here instead of racing to catch up.
        (f.since, f.shown) = if due > f.shown + 4 { (Instant::now(), 0) } else { (f.since, f.shown + steps) };
        let cols = f.reel.cols as usize;
        let mut dirty: Vec<(usize, usize)> = Vec::new();
        for _ in 0..steps {
            // The reel was checked when it was loaded, so a delta always applies.
            _ = apply_delta(&f.reel.deltas, &mut f.at, &mut f.cells, |s, e| dirty.push((s, e)));
            f.frame += 1;
            if f.frame == f.reel.frames {
                (f.frame, f.at) = (0, 0);
            }
        }
        if steps > 1 {
            dirty.sort_unstable();
        }
        if dirty.is_empty() {
            return;
        }
        let cell = f.reel.cell[0] as usize * f.reel.cell[1] as usize;
        unsafe {
            let dc = GetDC(self.hwnd);
            blocks(&dirty, cols, cell, |b| f.draw(dc, b, strip));
            ReleaseDC(self.hwnd, dc);
        }
    }

    pub fn paint(&self, strip: &mut Vec<u32>) {
        unsafe {
            let mut ps = std::mem::zeroed();
            let dc = BeginPaint(self.hwnd, &mut ps);
            let Area { w, h, .. } = self.monitor.area;
            let brush = CreateSolidBrush((BG & 0xff00) | (BG >> 16) | (BG & 0xff) << 16);
            if let Some(f) = &self.film {
                let ([cw, ch], [x, y]) = (f.reel.cell.map(|v| v as i32), f.reel.origin);
                ExcludeClipRect(dc, x, y, x + f.reel.cols as i32 * cw, y + f.reel.rows as i32 * ch);
            }
            FillRect(dc, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
            SelectClipRgn(dc, null_mut());
            DeleteObject(brush);
            if let Some(f) = &self.film {
                let (cols, rows) = (f.reel.cols as usize, f.reel.rows as usize);
                (0..rows).for_each(|y| f.draw(dc, Block { x0: 0, x1: cols, y0: y, y1: y + 1 }, strip));
            }
            EndPaint(self.hwnd, &ps);
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Fails harmlessly when Explorer already took the window down with its parent.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

impl Film {
    fn draw(&self, dc: HDC, b: Block, buffer: &mut Vec<u32>) {
        let [cw, ch] = self.reel.cell;
        let cols = self.reel.cols as usize;
        let (w, h) = ((b.x1 - b.x0) as u32 * cw, (b.y1 - b.y0) as u32 * ch);
        let need = (w * h) as usize;
        if buffer.len() < need {
            buffer.resize(need, 0);
        }
        self.raster.block(&self.cells[b.y0 * cols + b.x0..], cols, (b.x1 - b.x0, b.y1 - b.y0), &mut buffer[..need]);
        let x = self.reel.origin[0] + b.x0 as i32 * cw as i32;
        let y = self.reel.origin[1] + b.y0 as i32 * ch as i32;
        let info = bitmap_info(w as i32, h as i32);
        // SAFETY: the buffer holds w * h pixels, as `info` says.
        unsafe { SetDIBitsToDevice(dc, x, y, w, h, 0, 0, 0, h, buffer.as_ptr().cast(), &info, DIB_RGB_COLORS) };
    }
}

/// A rectangle of cells, without its last column and row.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Block {
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
}

impl Block {
    fn area(self) -> usize {
        (self.x1 - self.x0) * (self.y1 - self.y0)
    }

    fn with(self, o: Block) -> Block {
        Block { x0: self.x0.min(o.x0), x1: self.x1.max(o.x1), y0: self.y0.min(o.y0), y1: self.y1.max(o.y1) }
    }
}

/// Every copy to the window costs as much as drawing about this many pixels (measured: 9 us
/// against 0.7 ns). So drawing up to that many unchanged pixels to save a copy pays off.
const COPY: usize = 12_000;
/// Largest block, in pixels. It bounds the buffer to 512 KB, or to one row where that is more.
const LARGEST: usize = 128 << 10;

/// Busy pieces change most of the screen. With more runs than this, sorting out blocks costs more
/// than it saves, so whole rows are drawn.
const BUSY: usize = 600;

/// Cover sorted runs of changed cells with few blocks. `cell` is the number of pixels in one.
fn blocks(runs: &[(usize, usize)], cols: usize, cell: usize, mut out: impl FnMut(Block)) {
    if runs.len() > BUSY {
        let end = runs.iter().map(|r| r.1).max().unwrap_or(0);
        let (first, last) = (runs[0].0 / cols, (end - 1) / cols);
        let tall = (LARGEST / (cols * cell)).max(1);
        for y0 in (first..=last).step_by(tall) {
            out(Block { x0: 0, x1: cols, y0, y1: (y0 + tall).min(last + 1) });
        }
        return;
    }
    let mut open: Vec<Block> = Vec::with_capacity(16);
    for &(start, end) in runs {
        let mut s = start;
        while s < end {
            let e = end.min((s / cols + 1) * cols);
            let y = s / cols;
            let mut new = Block { x0: s % cols, x1: (e - 1) % cols + 1, y0: y, y1: y + 1 };
            // Join the block that wastes least, then see if the result can join another.
            loop {
                let waste = |b: &Block| (new.with(*b).area() * cell).saturating_sub((new.area() + b.area()) * cell);
                let fits = |b: &Block| new.with(*b).y1 - new.with(*b).y0 == 1 || new.with(*b).area() * cell <= LARGEST;
                let best = (0..open.len()).filter(|&i| fits(&open[i])).min_by_key(|&i| waste(&open[i]));
                match best {
                    Some(i) if waste(&open[i]) < COPY => new = new.with(open.swap_remove(i)),
                    _ => break,
                }
            }
            if open.len() == 16 {
                let oldest = (0..16).min_by_key(|&i| open[i].y1).unwrap();
                out(open.swap_remove(oldest));
            }
            open.push(new);
            s = e;
        }
    }
    open.into_iter().for_each(out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(runs: &[(usize, usize)], cols: usize, cell: usize) -> Vec<Block> {
        let mut got = Vec::new();
        blocks(runs, cols, cell, |b| got.push(b));
        for &(s, e) in runs {
            for c in s..e {
                let (x, y) = (c % cols, c / cols);
                assert!(got.iter().any(|b| b.x0 <= x && x < b.x1 && b.y0 <= y && y < b.y1), "cell {c} is missing");
            }
        }
        got
    }

    #[test]
    fn close_changes_share_a_copy_and_distant_ones_do_not() {
        let near = cover(&[(5, 8), (105, 107), (204, 206)], 100, 64);
        assert_eq!(near, [Block { x0: 4, x1: 8, y0: 0, y1: 3 }]);
        assert_eq!(cover(&[(0, 1), (99, 100), (9900, 9901)], 100, 800).len(), 3);
    }

    #[test]
    fn every_changed_cell_is_covered_and_blocks_stay_small() {
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for _ in 0..200 {
            let (cols, cell) = (20 + next(300) as usize, 9 + next(900) as usize);
            let (mut runs, mut at) = (Vec::new(), 0);
            for _ in 0..next(900) {
                let s = at + next(90) as usize;
                at = s + 1 + next(400) as usize;
                runs.push((s, at));
            }
            for b in cover(&runs, cols, cell) {
                assert!(b.y1 - b.y0 == 1 || b.area() * cell <= LARGEST);
            }
        }
    }
}
