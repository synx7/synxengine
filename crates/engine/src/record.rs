//! Plays a piece once, fits it to a monitor and closes it into a seamless loop.
use crate::{Library, Piece};
use common::{
    DOT, INK,
    config::Fit,
    reel::{Reel, Tile, encode_delta},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

/// Width of a text cell as a share of its height, from upstream `CELL_W`.
const CELL_W: f64 = 0.602;
/// Dots per picture cell along each side, from upstream `density`.
const DENSITY: f64 = 1.31;
/// Start late enough that pieces which build up from nothing are under way.
const START: f64 = 5.0;
const LONGEST: f64 = 30.0;
const SHORTEST: f64 = 12.0;
/// Length of the dissolve that hides the join when a scene never repeats.
const DISSOLVE: f64 = 1.0;
/// Categories of scenes, which survive a new shape or a crop. The rest are interfaces, words
/// and objects: those stay whole.
pub const SCENES: [&str; 9] =
    ["algorithms", "animals", "cities", "cosmos", "demoscene", "india", "landscapes", "motion-lab", "weather"];

pub struct Want {
    pub w: u32,
    pub h: u32,
    pub fit: Fit,
    pub max_fps: u32,
    /// Stop recording after this long, once the loop has its shortest length.
    pub budget: Duration,
}

fn open<'a>(lib: &'a Library, slug: &str, want: &Want) -> Result<(Piece<'a>, Layout, bool), String> {
    let mut piece = Piece::load(lib, slug, None)?;
    if piece.is_picture() {
        let layout = Layout::picture(&piece, want);
        return Ok((piece, layout, true));
    }
    let scene = SCENES.contains(&piece.text(c"category").as_str());
    let layout = Layout::text(lib, slug, &mut piece, scene, want)?;
    Ok((Piece::load(lib, slug, layout.regrid)?, layout, scene))
}

/// A single frame, for a thumbnail.
pub fn still(lib: &Library, slug: &str, want: &Want) -> Result<Reel, String> {
    let (mut piece, layout, _) = open(lib, slug, want)?;
    piece.draw(START)?;
    let mut film = Film { frames: Vec::new(), sheet: Sheet::new(&piece), layout: &layout, fps: 1, fade: 1 };
    let frame =
        if piece.is_picture() { layout.dots(&piece, &mut film.sheet) } else { layout.cells(&piece, &mut film.sheet) };
    film.frames = vec![frame; 3];
    Ok(film.close(1))
}

/// Aim for loops of at most this many bytes.
const LARGEST: usize = 1 << 20;
/// Frames each thread draws before it asks for more work.
const BLOCK: usize = 12;

/// Record a loop. `early` gets a first short loop after about two seconds of animation, so there
/// is something to show while the rest is still being drawn.
pub fn record(lib: &Library, slug: &str, want: &Want, early: impl FnOnce(Reel) + Send) -> Result<Reel, String> {
    let began = Instant::now();
    let (mut piece, layout, scene) = open(lib, slug, want)?;
    let picture = piece.is_picture();

    // Slow pieces get a lower frame rate rather than a recording that takes minutes.
    let mut fps = piece.fps.min(want.max_fps).max(1);
    let clock = Instant::now();
    piece.draw(START)?;
    let mut cost = clock.elapsed().as_secs_f64();
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).clamp(1, 12));

    // A piece whose picture depends only on the time can be drawn on every core. Simulations
    // cannot. To tell them apart, jump a fresh copy ahead and compare it with one that got there
    // step by step. Cheap pieces skip this: one core has them done before the check would be.
    let mut parallel = false;
    if threads > 1 && cost * LONGEST * f64::from(fps) > 0.5 {
        let at = |i: u32| START + f64::from(i) / f64::from(fps);
        let clock = Instant::now();
        (1..4).for_each(|i| _ = piece.draw(at(i)));
        cost = clock.elapsed().as_secs_f64() / 3.0;
        let mut jumped = Piece::load(lib, slug, layout.regrid)?;
        _ = jumped.draw(at(3));
        parallel = jumped.ch == piece.ch && jumped.co == piece.co;
    }
    let speed = if parallel { threads as f64 } else { 1.0 };
    let affordable = want.budget.as_secs_f64() * 4.0 * speed / (cost * SHORTEST);
    fps = fps.min(affordable as u32).max(5);

    // Dissolving text shows garbled words, so only scenes do it. Others cut.
    let fade = if scene { (DISSOLVE * f64::from(fps)) as usize } else { 1 };
    let least = (SHORTEST * f64::from(fps)) as usize + fade + 1;
    let most = (LONGEST * f64::from(fps)) as usize + fade + 1;
    let next = AtomicUsize::new(0);
    let blocks = |piece: &mut Piece, out: Sender<(usize, Block)>| {
        loop {
            let start = next.fetch_add(BLOCK, Ordering::Relaxed);
            if start >= most || (start >= least && began.elapsed() > want.budget) {
                return;
            }
            let mut sheet = Sheet::new(piece);
            let frames = (start..start + BLOCK).map(|i| {
                // Some pieces throw at a few moments, upstream too. They hold their last frame then.
                _ = piece.draw(START + i as f64 / f64::from(fps));
                if picture { layout.dots(piece, &mut sheet) } else { layout.cells(piece, &mut sheet) }
            });
            let block = Block { frames: frames.collect(), tiles: std::mem::take(&mut sheet.tiles) };
            if out.send((start / BLOCK, block)).is_err() {
                return;
            }
        }
    };

    let mut film = Film { frames: Vec::new(), sheet: Sheet::new(&piece), layout: &layout, fps, fade };
    let mut early = Some(early);
    let mut take = |inbox: Receiver<(usize, Block)>| {
        let mut waiting = BTreeMap::new();
        for (i, block) in inbox {
            waiting.insert(i, block);
            while let Some(block) = waiting.remove(&(film.frames.len() / BLOCK)) {
                film.add(block);
            }
            if film.frames.len() > fps as usize * 2 + fade
                && let Some(early) = early.take()
            {
                early(film.close(usize::MAX));
            }
        }
    };
    std::thread::scope(|s| {
        let (out, inbox) = channel();
        if parallel {
            for _ in 0..threads {
                let (out, blocks) = (out.clone(), &blocks);
                s.spawn(move || {
                    if let Ok(mut piece) = Piece::load(lib, slug, layout.regrid) {
                        blocks(&mut piece, out);
                    }
                });
            }
            drop(out);
            take(inbox);
        } else {
            // The engine stays on this thread, and a second one stores what it draws.
            s.spawn(move || take(inbox));
            blocks(&mut piece, out);
        }
    });
    if film.frames.len() <= fade + 1 {
        return Err("no frames were drawn".into());
    }
    film.frames.truncate(most);
    let mut reel = film.close(least - fade - 1);
    // The wallpaper keeps the whole loop in memory, so a busy piece gets a shorter one.
    if reel.deltas.len() > LARGEST {
        let fits = film.frames.len() * LARGEST / reel.deltas.len();
        film.frames.truncate(fits.max(least));
        reel = film.close(least - fade - 1);
    }
    Ok(reel)
}

struct Block {
    frames: Vec<Vec<u16>>,
    tiles: Vec<Tile>,
}

struct Film<'a> {
    frames: Vec<Vec<u16>>,
    sheet: Sheet,
    layout: &'a Layout,
    fps: u32,
    fade: usize,
}

impl Film<'_> {
    /// Each block numbers its own tiles. Give them the numbers of the whole film.
    fn add(&mut self, block: Block) {
        let ids: Vec<u16> = block.tiles.iter().map(|&t| self.sheet.id(t)).collect();
        for mut frame in block.frames {
            frame.iter_mut().for_each(|c| *c = ids[usize::from(*c)]);
            self.frames.push(frame);
        }
    }

    fn close(&self, least: usize) -> Reel {
        let mut frames = self.frames.clone();
        close_loop(&mut frames, least, self.fade);
        // Number the tiles by how often they appear: the first 128 take one byte in a delta.
        let mut uses = vec![0u32; self.sheet.tiles.len()];
        frames.iter().flatten().for_each(|&c| uses[usize::from(c)] += 1);
        let mut order: Vec<usize> = (0..uses.len()).filter(|&i| uses[i] > 0).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(uses[i]));
        let mut ids = vec![0; uses.len()];
        order.iter().enumerate().for_each(|(new, &old)| ids[old] = new as u16);
        frames.iter_mut().flatten().for_each(|c| *c = ids[usize::from(*c)]);
        let mut deltas = Vec::new();
        for i in 0..frames.len() {
            encode_delta(&frames[i], &frames[(i + 1) % frames.len()], &mut deltas);
        }
        Reel {
            fps: self.fps,
            cols: self.layout.cols as u32,
            rows: self.layout.rows as u32,
            cell: self.layout.cell,
            origin: self.layout.origin,
            tiles: order.iter().map(|&i| self.sheet.tiles[i]).collect(),
            frames: frames.len() as u32,
            first: frames.swap_remove(0),
            deltas,
        }
    }
}

/// Cut `frames` where the motion best matches its start. A `fade` over 1 dissolves the join.
fn close_loop(frames: &mut Vec<Vec<u16>>, least: usize, fade: usize) {
    let differ = |a: &[u16], b: &[u16]| a.iter().zip(b).filter(|(x, y)| x != y).count();
    let last = frames.len() - fade - 1;
    let gap = |i: usize| differ(&frames[i], &frames[0]) + differ(&frames[i + 1], &frames[1]);
    let mut gaps: Vec<_> = (least.min(last)..=last).map(|i| (gap(i), i)).collect();
    let (best, at) = *gaps.iter().min_by_key(|g| g.0).unwrap();
    gaps.sort_unstable();
    let typical = gaps[gaps.len() / 2].0;
    // A clearly better match is a real repeat. Otherwise the longest loop is the best one.
    let end = if best * 2 <= typical { at } else { last };
    if best > 0 && fade > 1 {
        for k in 0..fade {
            let (head, tail) = frames.split_at_mut(end);
            for (c, (now, old)) in head[k].iter_mut().zip(&tail[k]).enumerate() {
                let order = (c as u32).wrapping_mul(2_654_435_769) >> 16;
                if order as usize * (fade + 1) >= (k + 1) << 16 {
                    *now = *old;
                }
            }
        }
    }
    frames.truncate(end);
}

/// Collects the distinct tiles of a recording.
struct Sheet {
    palette: HashMap<u32, u32>,
    tiles: Vec<Tile>,
    ids: HashMap<Tile, u16>,
}

impl Sheet {
    fn new(p: &Piece) -> Sheet {
        let mut s = Sheet { palette: p.palette(), tiles: Vec::new(), ids: HashMap::new() };
        s.id(Tile { glyph: 32, rgb: INK });
        s
    }

    fn id(&mut self, t: Tile) -> u16 {
        *self.ids.entry(t).or_insert_with(|| {
            self.tiles.push(t);
            (self.tiles.len() - 1).min(usize::from(u16::MAX)) as u16
        })
    }

    fn rgb(&self, key: u32) -> u32 {
        self.palette.get(&key).copied().unwrap_or(INK)
    }
}

struct Layout {
    cols: usize,
    rows: usize,
    cell: [u32; 2],
    origin: [i32; 2],
    /// Grid size to run the piece at, when it is not its own.
    regrid: Option<(usize, usize)>,
    /// Text: first piece column and row shown.
    crop: (usize, usize),
    /// Pictures: size in pixels of one picture cell.
    scale: f64,
    screen: (f64, f64),
}

impl Layout {
    fn text(lib: &Library, slug: &str, probe: &mut Piece, scene: bool, want: &Want) -> Result<Layout, String> {
        let (w, h) = (f64::from(want.w), f64::from(want.h));
        let (pc, pr) = (probe.cols as f64, probe.rows as f64);
        if want.fit == Fit::Auto && scene {
            // Same number of cells as the original, in the shape of this monitor.
            let largest = w.min(h) / 40.0;
            let cw = (w * h * CELL_W / (pc * pr)).sqrt().min(largest).round().max(4.0);
            let ch = (cw / CELL_W).round();
            let size = ((w / cw).ceil() as usize, (h / ch).ceil() as usize);
            if fills_out(lib, slug, probe, size)? {
                return Ok(Layout::centred(size, [cw, ch], Some(size), want));
            }
        }
        probe.draw(START)?;
        let cover = want.fit == Fit::Fill || (want.fit == Fit::Auto && scene && reaches_edges(probe));
        let (sx, sy) = (w / pc, h * CELL_W / pr);
        let cw = if cover { sx.max(sy).ceil() } else { (sx.min(sy) * 0.84).floor().max(1.0) };
        Ok(Layout::centred((probe.cols, probe.rows), [cw, (cw / CELL_W).round()], None, want))
    }

    /// Centre a grid on the monitor and keep only the cells that show.
    fn centred(grid: (usize, usize), cell: [f64; 2], regrid: Option<(usize, usize)>, want: &Want) -> Layout {
        let axis = |n: usize, px: f64, screen: u32| {
            let start = (i64::from(screen) - n as i64 * px as i64).div_euclid(2);
            let skip = (-start).max(0) / px as i64;
            let shown = (((i64::from(screen) - start) as f64 / px).ceil() as i64).min(n as i64) - skip;
            (skip as usize, shown as usize, (start + skip * px as i64) as i32)
        };
        let ((cx, cols, ox), (cy, rows, oy)) = (axis(grid.0, cell[0], want.w), axis(grid.1, cell[1], want.h));
        Layout {
            cols,
            rows,
            cell: cell.map(|v| v as u32),
            origin: [ox, oy],
            regrid,
            crop: (cx, cy),
            scale: 0.0,
            screen: (f64::from(want.w), f64::from(want.h)),
        }
    }

    fn picture(p: &Piece, want: &Want) -> Layout {
        let (w, h) = (f64::from(want.w), f64::from(want.h));
        let (sx, sy) = (w / p.cols as f64, h / p.rows as f64);
        let scale = if want.fit == Fit::Whole { sx.min(sy) * 0.84 } else { sx.max(sy) };
        // Heavy crops would make dots huge. The picture is resampled, so cap their size instead.
        let dot = (scale / DENSITY).min(w.min(h) / 120.0).round().max(3.0);
        let size = ((w / dot).ceil() as usize, (h / dot).ceil() as usize);
        Layout { scale, ..Layout::centred(size, [dot, dot], None, want) }
    }

    fn cells(&self, p: &Piece, sheet: &mut Sheet) -> Vec<u16> {
        let mut out = Vec::with_capacity(self.cols * self.rows);
        for y in 0..self.rows {
            for x in 0..self.cols {
                let i = (y + self.crop.1) * p.cols + x + self.crop.0;
                let (glyph, key) = (p.ch[i], p.co[i]);
                out.push(if glyph == 32 { 0 } else { sheet.id(Tile { glyph, rgb: sheet.rgb(key) }) });
            }
        }
        out
    }

    /// Halftone, after upstream `paintTone`: brightness is spread between its 4th and 98.5th
    /// percentile, then an ordered 4 x 4 pattern picks one of four dot sizes.
    fn dots(&self, p: &Piece, sheet: &mut Sheet) -> Vec<u16> {
        const BAYER: [f64; 16] = [0., 8., 2., 10., 12., 4., 14., 6., 3., 11., 1., 9., 15., 7., 13., 5.];
        let light: Vec<f64> =
            p.ch.iter().zip(&p.co).map(|(&g, &k)| if g == 32 { -1.0 } else { ink(g) * luma(sheet.rgb(k)) }).collect();
        let (low, high) = spread(&light);
        let (left, top) = (
            (self.screen.0 - p.cols as f64 * self.scale) / 2.0,
            (self.screen.1 - p.rows as f64 * self.scale) / 2.0,
        );
        let mut colors = HashMap::new();
        let mut out = Vec::with_capacity(self.cols * self.rows);
        for j in 0..self.rows {
            for i in 0..self.cols {
                let at = |n: usize, origin: i32, start: f64| {
                    ((n as f64 + 0.5) * f64::from(self.cell[0]) + f64::from(origin) - start) / self.scale - 0.5
                };
                let (fx, fy) = (at(i, self.origin[0], left), at(j, self.origin[1], top));
                if fx < -0.5 || fy < -0.5 || fx > p.cols as f64 - 0.5 || fy > p.rows as f64 - 0.5 {
                    out.push(0);
                    continue;
                }
                let (x0, y0) = (fx.max(0.0) as usize, fy.max(0.0) as usize);
                let (x1, y1) = ((x0 + 1).min(p.cols - 1), (y0 + 1).min(p.rows - 1));
                let (tx, ty) = ((fx - x0 as f64).clamp(0.0, 1.0), (fy - y0 as f64).clamp(0.0, 1.0));
                let v = |x: usize, y: usize| light[y * p.cols + x].max(0.0);
                let value = (v(x0, y0) * (1.0 - tx) + v(x1, y0) * tx) * (1.0 - ty)
                    + (v(x0, y1) * (1.0 - tx) + v(x1, y1) * tx) * ty;
                let near = if ty < 0.5 { y0 } else { y1 } * p.cols + if tx < 0.5 { x0 } else { x1 };
                if light[near] < 0.0 {
                    out.push(0);
                    continue;
                }
                let tone = ((value - low) / (high - low)).clamp(0.0, 1.0).powf(1.1) * 4.0 - 0.5;
                let up = tone - tone.floor() > (BAYER[(j & 3) * 4 + (i & 3)] + 0.5) / 16.0;
                let level = tone.floor() as i32 + i32::from(up);
                out.push(if level < 0 {
                    0
                } else {
                    let (key, level) = (p.co[near], level.min(3) as u32);
                    let rgb = *colors.entry(key).or_insert_with(|| brighten(sheet.rgb(key)));
                    sheet.id(Tile { glyph: DOT + level, rgb })
                });
            }
        }
        out
    }
}

/// Ink a glyph puts in its cell. Pictures only use the block characters.
fn ink(glyph: u32) -> f64 {
    const LEVELS: [f64; 8] = [0.135, 0.257, 0.378, 0.51, 0.635, 0.757, 0.878, 1.0];
    match glyph {
        0x2581..=0x2588 => LEVELS[glyph as usize - 0x2581],
        0x2591..=0x2593 => f64::from(glyph - 0x2590) * 0.25,
        _ => 0.4,
    }
}

fn channels(rgb: u32) -> [f64; 3] {
    [16, 8, 0].map(|s| f64::from((rgb >> s) & 255))
}

fn luma(rgb: u32) -> f64 {
    let [r, g, b] = channels(rgb);
    (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0
}

/// Lift a colour towards full brightness: in a halftone the dot size carries the shading.
fn brighten(rgb: u32) -> u32 {
    let c = channels(rgb);
    let f = 255.0 / c.iter().fold(1.0, |a: f64, &b| a.max(b)) * 0.82 + 0.18;
    c.iter().fold(0, |acc, v| (acc << 8) | (v * f).round().min(255.0) as u32)
}

fn spread(light: &[f64]) -> (f64, f64) {
    const BINS: usize = 512;
    let max = light.iter().fold(0.0, |a: f64, &b| a.max(b)).max(1e-9);
    let (mut bins, mut n) = ([0u32; BINS], 0.0);
    for v in light.iter().filter(|v| **v >= 0.0) {
        bins[((v / max * BINS as f64) as usize).min(BINS - 1)] += 1;
        n += 1.0;
    }
    let percentile = |q: f64| {
        let mut sum = 0.0;
        let hit = bins.iter().position(|&b| {
            sum += f64::from(b);
            sum >= q * n
        });
        (hit.unwrap_or(BINS - 1) as f64 + 0.5) / BINS as f64 * max
    };
    let low = percentile(0.04);
    (low, percentile(0.985).max(low + 1e-4))
}

/// Share of inked cells in each block of a coarse map laid over the grid.
fn density(p: &Piece) -> [f64; 24] {
    let (mut ink, mut all) = ([0.0; 24], [0.0f64; 24]);
    for (i, &g) in p.ch.iter().enumerate() {
        let b = (i / p.cols * 4 / p.rows) * 6 + i % p.cols * 6 / p.cols;
        all[b] += 1.0;
        ink[b] += f64::from(u8::from(g != 32));
    }
    std::array::from_fn(|i| ink[i] / all[i].max(1.0))
}

/// Does the piece draw the same composition at another grid size? Many read their size from
/// `meta` and do. Others have fixed positions and would leave part of the monitor empty.
fn fills_out(lib: &Library, slug: &str, probe: &mut Piece, size: (usize, usize)) -> Result<bool, String> {
    let Ok(mut other) = Piece::load(lib, slug, Some(size)) else { return Ok(false) };
    for t in [START, START + 4.7, START + 11.3] {
        probe.draw(t)?;
        if other.draw(t).is_err() {
            return Ok(false);
        }
        let (a, b) = (density(probe), density(&other));
        let off: f64 = a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum();
        if off > a.iter().sum::<f64>() * 0.35 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Full-bleed art can be cropped. Art with empty space around it must stay whole.
fn reaches_edges(p: &Piece) -> bool {
    let (c, r) = (p.cols, p.rows);
    let edge = (0..c).flat_map(|x| [x, (r - 1) * c + x]).chain((0..r).flat_map(|y| [y * c, y * c + c - 1]));
    edge.filter(|&i| p.ch[i] != 32).count() * 10 > (c + r) * 2 * 6
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(w: u32, h: u32) -> Want {
        Want { w, h, fit: Fit::Auto, max_fps: 20, budget: Duration::from_secs(1) }
    }

    /// The shown cells must cover the monitor on every shape, with no cell fully outside it.
    #[test]
    fn a_covering_grid_leaves_no_gap() {
        for (w, h) in [(1920, 1080), (1080, 1920), (3440, 1440), (5120, 1440), (3840, 2160), (1366, 768)] {
            for cw in [9.0, 17.0, 32.0, 53.0] {
                let (cols, rows) = ((f64::from(w) / cw).ceil() as usize + 7, (f64::from(h) / cw).ceil() as usize + 4);
                let l = Layout::centred((cols, rows), [cw, cw], None, &want(w, h));
                for (o, n, screen) in [(l.origin[0], l.cols, w), (l.origin[1], l.rows, h)] {
                    let end = o + (n as f64 * cw) as i32;
                    assert!(o <= 0 && o > -(cw as i32) && end >= screen as i32 && end < screen as i32 + cw as i32);
                }
            }
        }
    }

    #[test]
    fn a_repeat_is_cut_exactly() {
        let mut f: Vec<Vec<u16>> = (0..100).map(|i| vec![i % 30, (i % 30) * 3]).collect();
        close_loop(&mut f, 20, 5);
        assert_eq!(f.len() % 30, 0);
        assert_eq!(f[0], [0, 0]);
    }

    #[test]
    fn a_join_without_a_repeat_dissolves() {
        let mut f: Vec<Vec<u16>> = (0..100u16).map(|i| vec![i; 1000]).collect();
        close_loop(&mut f, 20, 9);
        assert_eq!(f.len(), 90);
        let old = |k: usize| f[k].iter().filter(|&&v| usize::from(v) == 90 + k).count();
        assert!(old(0) > 850 && (400..600).contains(&old(4)) && old(8) < 150, "{} {} {}", old(0), old(4), old(8));
    }
}
