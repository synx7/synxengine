//! Plays a piece once, fits it to a monitor and closes it into a seamless loop.
use crate::{Library, Piece};
use common::{
    DOT, INK, SQUARE,
    config::Fit,
    raster,
    reel::{Reel, Tile, encode_delta},
    style::{Look, Style},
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
/// Dot radii as a share of the dot pitch at normal size, from upstream `SIZES`.
const RADII: [f64; 4] = [0.0786, 0.1965, 0.334, 0.5187];
/// The density upstream draws with, in percent.
const NORMAL_DENSITY: f64 = 131.0;
/// Upstream `gamma` at no contrast, and what full contrast adds.
const GAMMA: (f64, f64) = (0.35, 0.8);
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
    pub style: Style,
    pub max_fps: u32,
    /// Stop recording after this long, once the loop has its shortest length.
    pub budget: Duration,
}

/// A piece, ready to be recorded.
struct Setup<'a> {
    piece: Piece<'a>,
    layout: Layout,
    pen: Pen,
    scene: bool,
}

fn open<'a>(lib: &'a Library, slug: &str, want: &Want) -> Result<Setup<'a>, String> {
    let style = &want.style;
    let mut piece = Piece::load(lib, slug, None)?;
    let picture = piece.is_picture();
    let ramp = if style.chars.is_empty() { style.look.chars() } else { Some(&*style.chars) }.map(ramp);
    let shape = match style.look {
        _ if ramp.is_some() => None,
        Look::Dots => Some(Shape::Dots),
        Look::Squares => Some(Shape::Squares),
        Look::Dither => Some(Shape::Dither),
        _ if picture => Some(Shape::Dots),
        _ => None,
    };
    if picture {
        let shape = shape.unwrap_or_else(|| Shape::Ramp(ramp.unwrap_or_default()));
        let layout = Layout::picture(&piece, &shape, want);
        return Ok(Setup { piece, layout, pen: Pen::Sampled(shape), scene: true });
    }
    let scene = SCENES.contains(&piece.text(c"category").as_str());
    let mut layout = Layout::text(lib, slug, &mut piece, scene, want)?;
    let pen = match (shape, ramp) {
        // Dots and blocks sit on their own grid, so they redraw everything or nothing. Interfaces
        // and lettering stay readable unless the user asks for it.
        (Some(shape), _) if style.restyle_text || mostly_shading(&piece) => {
            layout = layout.sampled(&shape, want);
            Pen::Sampled(shape)
        }
        // A piece that keeps its own grid would ignore the density, so its shading gets a new one.
        (None, Some(ramp)) if layout.regrid.is_none() && (style.restyle_text || mostly_shading(&piece)) => {
            let shape = Shape::Ramp(ramp);
            layout = layout.sampled(&shape, want);
            Pen::Sampled(shape)
        }
        (None, Some(ramp)) => Pen::Ramp(ramp),
        _ => Pen::Cells,
    };
    Ok(Setup { piece: Piece::load(lib, slug, layout.regrid)?, layout, pen, scene })
}

/// How frames become tiles.
enum Pen {
    /// The characters of the piece itself.
    Cells,
    /// Its cells, with shading redrawn in these characters, light to dark.
    Ramp(Vec<u32>),
    /// A new grid over the picture.
    Sampled(Shape),
}

enum Shape {
    Dots,
    Squares,
    Dither,
    Ramp(Vec<u32>),
}

/// Characters sorted by how much of the cell they fill.
fn ramp(chars: &str) -> Vec<u32> {
    let mut v: Vec<(f64, u32)> = chars.chars().map(|c| (ink(c as u32), c as u32)).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|c| c.1).collect()
}

/// A single frame, for a thumbnail.
pub fn still(lib: &Library, slug: &str, want: &Want) -> Result<Reel, String> {
    let Setup { mut piece, layout, pen, .. } = open(lib, slug, want)?;
    piece.draw(START)?;
    let mut film = Film { frames: Vec::new(), sheet: Sheet::new(&piece), layout: &layout, fps: 1, fade: 1 };
    film.frames = vec![layout.draw(&pen, &piece, &want.style, &mut film.sheet); 3];
    Ok(film.close(1))
}

/// Aim for loops of at most this many bytes.
const LARGEST: usize = 3 << 19;
/// Frames each thread draws before it asks for more work.
const BLOCK: usize = 12;

/// Record a loop. `early` gets a first short loop after about two seconds of animation, so there
/// is something to show while the rest is still being drawn.
pub fn record(lib: &Library, slug: &str, want: &Want, early: impl FnOnce(Reel) + Send) -> Result<Reel, String> {
    let began = Instant::now();
    let Setup { mut piece, layout, pen, scene } = open(lib, slug, want)?;
    let speed = f64::from(want.style.speed) / 100.0;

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
        let at = |i: u32| START + f64::from(i) * speed / f64::from(fps);
        let clock = Instant::now();
        (1..4).for_each(|i| _ = piece.draw(at(i)));
        cost = clock.elapsed().as_secs_f64() / 3.0;
        let mut jumped = Piece::load(lib, slug, layout.regrid)?;
        _ = jumped.draw(at(3));
        parallel = jumped.ch == piece.ch && jumped.co == piece.co;
    }
    let cores = if parallel { threads as f64 } else { 1.0 };
    let affordable = want.budget.as_secs_f64() * 4.0 * cores / (cost * SHORTEST);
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
                _ = piece.draw(START + i as f64 * speed / f64::from(fps));
                layout.draw(&pen, piece, &want.style, &mut sheet)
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
    one_color: bool,
    tiles: Vec<Tile>,
    ids: HashMap<Tile, u16>,
}

impl Sheet {
    fn new(p: &Piece) -> Sheet {
        let mut s = Sheet { palette: p.palette(), one_color: false, tiles: Vec::new(), ids: HashMap::new() };
        s.id(Tile { glyph: 32, rgb: INK });
        s
    }

    fn id(&mut self, t: Tile) -> u16 {
        *self.ids.entry(t).or_insert_with(|| {
            self.tiles.push(t);
            (self.tiles.len() - 1).min(usize::from(u16::MAX)) as u16
        })
    }

    fn palette_rgb(&self, key: u32) -> u32 {
        self.palette.get(&key).copied().unwrap_or(INK)
    }

    fn rgb(&self, key: u32) -> u32 {
        if self.one_color { INK } else { self.palette_rgb(key) }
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
    /// Where cell 0,0 of the piece starts on the monitor, and the size of its cells, in pixels.
    source: [(f64, f64); 2],
}

impl Layout {
    fn text(lib: &Library, slug: &str, probe: &mut Piece, scene: bool, want: &Want) -> Result<Layout, String> {
        let (w, h) = (f64::from(want.w), f64::from(want.h));
        let (pc, pr) = (probe.cols as f64, probe.rows as f64);
        if want.fit == Fit::Auto && scene {
            // At normal density as many cells as the original, in the shape of this monitor.
            let normal = (w * h * CELL_W / (pc * pr)).sqrt().min(w.min(h) / 40.0);
            let cw = (normal * NORMAL_DENSITY / f64::from(want.style.density)).round().max(5.0);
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
            source: [(f64::from(ox) - cx as f64 * cell[0], cell[0]), (f64::from(oy) - cy as f64 * cell[1], cell[1])],
        }
    }

    fn picture(p: &Piece, shape: &Shape, want: &Want) -> Layout {
        let (w, h) = (f64::from(want.w), f64::from(want.h));
        let (pc, pr) = (p.cols as f64, p.rows as f64);
        let scale = if want.fit == Fit::Whole { (w / pc).min(h / pr) * 0.84 } else { (w / pc).max(h / pr) };
        let own = Layout::centred((p.cols, p.rows), [1.0, 1.0], None, want);
        let source = [((w - pc * scale) / 2.0, scale), ((h - pr * scale) / 2.0, scale)];
        Layout { source, ..own }.sampled(shape, want)
    }

    /// Lay a grid for `shape` over the whole monitor. It samples the piece where that shows.
    fn sampled(&self, shape: &Shape, want: &Want) -> Layout {
        let (w, h) = (f64::from(want.w), f64::from(want.h));
        // Heavy crops would make dots huge. The picture is resampled, so cap their size instead.
        let cell = self.source[0].1.min(w.min(h) / 92.0);
        let pitch = |per_cell: f64, least: f64| {
            (cell / (per_cell * f64::from(want.style.density) / NORMAL_DENSITY)).round().max(least)
        };
        let size = match shape {
            Shape::Dots | Shape::Squares => [pitch(1.31, 3.0); 2],
            Shape::Dither => [pitch(2.0, 2.0); 2],
            Shape::Ramp(_) => {
                let cw = pitch(0.9, 5.0);
                [cw, (cw / CELL_W).round()]
            }
        };
        let grid = ((w / size[0]).ceil() as usize, (h / size[1]).ceil() as usize);
        Layout { source: self.source, regrid: self.regrid, ..Layout::centred(grid, size, None, want) }
    }

    fn draw(&self, pen: &Pen, p: &Piece, style: &Style, sheet: &mut Sheet) -> Vec<u16> {
        sheet.one_color = style.one_color;
        match pen {
            Pen::Cells => self.cells(p, None, style, sheet),
            Pen::Ramp(ramp) => self.cells(p, Some(ramp), style, sheet),
            Pen::Sampled(shape) => self.sample(p, shape, style, sheet),
        }
    }

    fn cells(&self, p: &Piece, ramp: Option<&[u32]>, style: &Style, sheet: &mut Sheet) -> Vec<u16> {
        let tones = ramp.map(|r| (r, tones(p, sheet, style)));
        let mut out = Vec::with_capacity(self.cols * self.rows);
        for y in 0..self.rows {
            for x in 0..self.cols {
                let i = (y + self.crop.1) * p.cols + x + self.crop.0;
                let mut tile = Tile { glyph: p.ch[i], rgb: sheet.rgb(p.co[i]) };
                if let Some((ramp, tones)) = &tones
                    && tones[i] >= 0.0
                {
                    let step = (tones[i] * ramp.len() as f64) as usize;
                    tile.glyph = if tones[i] == 0.0 { 32 } else { ramp[step.min(ramp.len() - 1)] };
                    tile.rgb = lift(tile.rgb);
                }
                out.push(if tile.glyph == 32 { 0 } else { sheet.id(tile) });
            }
        }
        out
    }

    /// Halftone, after upstream `paintTone`: brightness is spread between its 4th and 98.5th
    /// percentile. An ordered pattern then picks a dot size, a character, or on and off.
    fn sample(&self, p: &Piece, shape: &Shape, style: &Style, sheet: &mut Sheet) -> Vec<u16> {
        let mut known = HashMap::new();
        let mut light = |g: u32, k: u32| *known.entry((g, k)).or_insert_with(|| ink(g) * luma(sheet.palette_rgb(k)));
        let light: Vec<f64> = p.ch.iter().zip(&p.co).map(|(&g, &k)| if g == 32 { -1.0 } else { light(g, k) }).collect();
        let (low, high) = spread(&light);
        let curve = 1.1 * gamma(style) / GAMMA.0;
        let mut colors = HashMap::new();
        let mut out = Vec::with_capacity(self.cols * self.rows);
        for j in 0..self.rows {
            for i in 0..self.cols {
                let at = |axis: usize, n: usize| {
                    let (start, size) = self.source[axis];
                    ((n as f64 + 0.5) * f64::from(self.cell[axis]) + f64::from(self.origin[axis]) - start) / size - 0.5
                };
                let (fx, fy) = (at(0, i), at(1, j));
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
                let tone = ((value - low) / (high - low)).clamp(0.0, 1.0).powf(curve);
                let glyph = match shape {
                    Shape::Dither => (tone > (bayer8(i, j) + 0.5) / 64.0).then_some(0x2588),
                    Shape::Ramp(r) => stepped(tone, r.len(), i, j).map(|n| r[n]),
                    Shape::Dots | Shape::Squares => stepped(tone, RADII.len(), i, j).map(|n| {
                        let square = matches!(shape, Shape::Squares);
                        // Half the side of a square with the area of the dot.
                        let size = RADII[n] * f64::from(style.dot_size) / 51.0 * if square { 0.886 } else { 1.0 };
                        (if square { SQUARE } else { DOT }) + (size * 200.0).round().clamp(1.0, 255.0) as u32
                    }),
                };
                out.push(match glyph {
                    None => 0,
                    Some(glyph) => {
                        let rgb = *colors.entry(p.co[near]).or_insert_with_key(|&k| brighten(sheet.rgb(k)));
                        sheet.id(Tile { glyph, rgb })
                    }
                });
            }
        }
        out
    }
}

/// Which of `n` steps a tone falls on. An ordered 4 x 4 pattern blends neighbouring steps.
fn stepped(tone: f64, n: usize, x: usize, y: usize) -> Option<usize> {
    const BAYER: [f64; 16] = [0., 8., 2., 10., 12., 4., 14., 6., 3., 11., 1., 9., 15., 7., 13., 5.];
    let t = tone * n as f64 - 0.5;
    let up = t - t.floor() > (BAYER[(y & 3) * 4 + (x & 3)] + 0.5) / 16.0;
    let step = t.floor() as i64 + i64::from(up);
    (step >= 0).then_some((step as usize).min(n - 1))
}

/// Threshold 0..64 of an 8 x 8 ordered pattern.
fn bayer8(x: usize, y: usize) -> f64 {
    (0..3).fold(0, |v, bit| {
        let (a, b) = ((x >> bit) & 1, (y >> bit) & 1);
        v | ((a ^ b) * 2 + b) << (2 * (2 - bit))
    }) as f64
}

fn gamma(style: &Style) -> f64 {
    GAMMA.0 + GAMMA.1 * f64::from(style.contrast) / 100.0
}

/// Does a look redraw this character? Shading blocks, and the punctuation of pieces that shade
/// with it, such as a spinning torus.
fn shading(p: &Piece) -> impl Fn(u32) -> bool {
    let ramp = |g: u32| char::from_u32(g).is_some_and(|c| ".,:;-~=+*!#%@$&".contains(c));
    let count = |f: &dyn Fn(u32) -> bool| p.ch.iter().filter(|&&g| g != 32 && f(g)).count();
    let letter = |g: u32| char::from_u32(g).is_some_and(|c| c.is_ascii_alphanumeric());
    let inked = count(&|_| true);
    let rendered = inked > 0 && count(&ramp) * 2 >= inked && count(&letter) * 20 < inked;
    move |g| (0x2580..=0x259f).contains(&g) || rendered && ramp(g)
}

fn mostly_shading(p: &Piece) -> bool {
    let shade = shading(p);
    let (inked, shaded) =
        p.ch.iter().filter(|&&g| g != 32).fold((0, 0), |(n, s), &g| (n + 1, s + usize::from(shade(g))));
    shaded * 4 >= inked
}

/// After upstream `densityGrid`: how dark each cell is, 0 to 1 over the range of the frame, or
/// -1 for cells that keep their character.
fn tones(p: &Piece, sheet: &Sheet, style: &Style) -> Vec<f64> {
    let shade = shading(p);
    let mut known = HashMap::new();
    let mut tone = |g: u32, k: u32| *known.entry((g, k)).or_insert_with(|| ink(g) * luma(sheet.palette_rgb(k)));
    let redraw = |g: u32| g != 32 && (style.restyle_text || shade(g));
    let mut v: Vec<f64> = p.ch.iter().zip(&p.co).map(|(&g, &k)| if redraw(g) { tone(g, k) } else { -1.0 }).collect();
    let max = v.iter().fold(0.0, |a: f64, &b| a.max(b));
    let min = v.iter().filter(|t| **t >= 0.004).fold(max, |a, &b| a.min(b));
    let low = if max - min > 0.05 { min } else { 0.0 };
    for t in v.iter_mut().filter(|t| **t >= 0.0) {
        *t = if *t < 0.004 { 0.0 } else { ((*t - low).max(0.0) / (max - low)).powf(gamma(style)).max(1e-4) };
    }
    v
}

/// After upstream `lift`: raise dark colours, because the characters carry the shading now.
fn lift(rgb: u32) -> u32 {
    let c = channels(rgb).map(|v| v / 255.0);
    let (max, min) = (c.iter().fold(0.0, |a: f64, &b| a.max(b)), c.iter().fold(1.0, |a: f64, &b| a.min(b)));
    let (light, range) = ((max + min) / 2.0, max - min);
    let to = light.max(0.2 + 0.5 * light.sqrt());
    let spread = |l: f64| 1.0 - (2.0 * l - 1.0).abs();
    let keep = if range > 0.0 { spread(to) / spread(light) } else { 0.0 };
    c.iter().fold(0, |acc, v| (acc << 8) | (((v - light) * keep + to).clamp(0.0, 1.0) * 255.0).round() as u32)
}

/// Ink a glyph puts in its cell. Shading counts as its nominal darkness, as upstream has it.
fn ink(glyph: u32) -> f64 {
    const LEVELS: [f64; 8] = [0.135, 0.257, 0.378, 0.51, 0.635, 0.757, 0.878, 1.0];
    match glyph {
        0x2581..=0x2588 => LEVELS[glyph as usize - 0x2581],
        0x2591..=0x2593 => f64::from(glyph - 0x2590) * 0.25,
        _ => f64::from(raster::ink(glyph)),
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

/// How much light falls on each part of a piece from top to bottom, then from left to right.
/// It is a sum over the frames given, so moving and random detail evens out.
fn light_profile(p: &mut Piece, times: &[f64]) -> Result<[f64; 10], String> {
    const ROWS: usize = 4;
    let palette = p.palette();
    let mut known = HashMap::new();
    let mut light = [0.0; 10];
    for &t in times {
        p.draw(t)?;
        for (i, (&g, &k)) in p.ch.iter().zip(&p.co).enumerate() {
            let v = *known
                .entry((g, k))
                .or_insert_with(|| if g == 32 { 0.0 } else { ink(g) * luma(palette.get(&k).copied().unwrap_or(INK)) });
            light[i / p.cols * ROWS / p.rows] += v;
            light[ROWS + i % p.cols * (10 - ROWS) / p.cols] += v;
        }
    }
    Ok(light.map(|v| v / p.ch.len() as f64))
}

/// Does the piece draw the same composition at another grid size? Many read their size from
/// `meta` and do. Others have fixed positions, and would sit in a corner of the monitor.
fn fills_out(lib: &Library, slug: &str, probe: &mut Piece, size: (usize, usize)) -> Result<bool, String> {
    let times = [0.0, 1.3, 2.9, 4.7, 7.9, 11.3].map(|t| START + t);
    let Ok(mut other) = Piece::load(lib, slug, Some(size)) else { return Ok(false) };
    let own = light_profile(probe, &times)?;
    let Ok(new) = light_profile(&mut other, &times) else { return Ok(false) };
    let off: f64 = own.iter().zip(&new).map(|(a, b)| (a - b).abs()).sum();
    Ok(off <= own.iter().sum::<f64>() * 0.4)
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
        Want { w, h, fit: Fit::Auto, style: Style::default(), max_fps: 20, budget: Duration::from_secs(1) }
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
    fn ordered_patterns_use_every_threshold_once() {
        let mut seen: Vec<u32> = (0..64).map(|i| bayer8(i % 8, i / 8) as u32).collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..64).collect::<Vec<_>>());
    }

    #[test]
    fn ramps_run_from_light_to_dark() {
        assert_eq!(ramp("@.#:").first(), Some(&('.' as u32)));
        assert_eq!(ramp("\u{2588}\u{2591}\u{2593}"), [0x2591, 0x2593, 0x2588]);
    }

    #[test]
    fn lifting_keeps_the_hue_and_raises_dark_colours() {
        assert_eq!(lift(0xffffff), 0xffffff);
        let [r, g, b] = channels(lift(0x200000));
        assert!(r > 150.0 && g == b && g < r / 2.0, "{r} {g} {b}");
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
