//! Maintenance tasks. Run with `cargo run --release -p xtask -- <task>`:
//!
//! - `pack <ascii-magic-art>` builds the files in `assets` from a checkout.
//! - `verify <golden.txt>` compares every piece with frames from `tools/golden.mjs` (Node).
//! - `record-all <w>x<h> [n]` records every (nth) piece at that monitor size and reports cost and failures.
//! - `sheet <w>x<h> <out.bmp> <style> <piece>...` draws how pieces look on such a monitor. A style
//!   is written as in the config file, for example `dots.0.51.131.0.0.100.`.
use common::{BG, config::Fit, raster::Raster, reel::Reel, style::Style, thumbs};
use engine::{Library, Piece, SCENES, Want, record, still};
use std::{
    collections::HashMap,
    env,
    error::Error,
    fs,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

type Res<T> = Result<T, Box<dyn Error>>;

fn main() -> Res<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["pack", from] => pack(Path::new(from)),
        ["verify", golden] => verify(golden),
        ["record-all", size] => record_all(size, 1),
        ["record-all", size, every] => record_all(size, every.parse()?),
        ["sheet", size, out, style, ref pieces @ ..] => sheet(size, out, style, pieces),
        _ => Err("usage: pack <upstream> | verify <golden.txt> | record-all <w>x<h> [n] | sheet <w>x<h> <out.bmp> <style> <piece>...".into()),
    }
}

fn library() -> Res<Library> {
    Library::unpack(&fs::read("assets/library.bin")?).ok_or_else(|| "assets/library.bin is damaged".into())
}

fn pack(from: &Path) -> Res<()> {
    let js = Path::new("crates/engine/js");
    let mut files = vec![
        ("lib/kit.js".to_string(), fs::read(js.join("kit.js"))?),
        ("lib/kit-arrays.js".into(), fs::read(js.join("kit-arrays.js"))?),
        ("lib/locale.js".into(), fs::read(js.join("locale.js"))?),
        ("lib/kit-upstream.js".into(), fs::read(from.join("lib/kit.js"))?),
        ("lib/scene.js".into(), steady_colors(&fs::read_to_string(from.join("lib/scene.js"))?).into_bytes()),
        ("lib/image.js".into(), fs::read(from.join("lib/image.js"))?),
    ];
    for entry in fs::read_dir(from.join("pieces"))? {
        let path = entry?.path();
        let mut src = steady_colors(&fs::read_to_string(&path)?);
        if ["ch", "co", "z"].iter().any(|f| src.contains(&format!(".{f}[")) || src.contains(&format!(".{f}."))) {
            src = src.replace("../lib/kit.js", "../lib/kit-arrays.js");
        }
        files.push((format!("pieces/{}", path.file_name().unwrap().to_string_lossy()), src.into_bytes()));
    }
    files.sort();
    let lib = Library::new(files);
    // The index and the thumbnails share the order of the gallery: scenes, then the rest, by name.
    let mut rows = Vec::new();
    for slug in lib.pieces() {
        let p = Piece::load(&lib, &slug, None).map_err(|e| format!("{slug}: {e}"))?;
        let mut row = [c"name", c"category", c"note"].map(|k| p.text(k).replace(['\t', '\n'], " "));
        let scene = SCENES.contains(&row[1].as_str());
        row[1] = row[1].replace('-', " ");
        row[1][..1].make_ascii_uppercase();
        rows.push(((!scene, row[0].to_lowercase()), slug, row.join("\t")));
    }
    rows.sort();
    let index: String = rows.iter().map(|(_, slug, row)| format!("{slug}\t{row}\n")).collect();
    let thumbs = rows.iter().map(|(_, slug, _)| thumb(&lib, slug)).collect::<Res<Vec<_>>>()?;
    let thumbs = thumbs::pack_all(&thumbs);
    let packed = lib.pack();
    fs::create_dir_all("assets")?;
    fs::write("assets/library.bin", &packed)?;
    fs::write("assets/thumbs.bin", &thumbs)?;
    fs::write("assets/index.tsv", index)?;
    println!("{} pieces: library {} KB, thumbnails {} KB", rows.len(), packed.len() / 1024, thumbs.len() / 1024);
    Ok(())
}

/// Compares glyphs exactly and colours closely: `steady_colors` may pick a neighbouring shade.
/// Golden lines are `slug \t t \t text rows joined by \x01 \t colour rows joined by \x01`.
fn verify(golden: &str) -> Res<()> {
    let lib = library()?;
    let text = fs::read_to_string(golden)?;
    let (mut frames, mut cells, mut wrong, mut worst) = (0, 0usize, 0usize, Vec::new());
    let mut open: HashMap<&str, Piece> = HashMap::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if !open.contains_key(f[0]) {
            open.clear();
            open.insert(f[0], Piece::load(&lib, f[0], None).map_err(|e| format!("{}: {e}", f[0]))?);
        }
        let p = open.get_mut(f[0]).unwrap();
        p.draw(f[1].parse()?).map_err(|e| format!("{}: {e}", f[0]))?;
        let want = |s: &str| s.chars().filter(|&c| c != '\x01').map(u32::from).collect::<Vec<_>>();
        let (ch, co) = (want(f[2]), want(f[3]));
        let palette = p.palette();
        let near = |a: u32, b: u32| {
            let rgb = |k| palette.get(&k).copied().unwrap_or(common::INK);
            let apart = |s: u32| ((rgb(a) >> s) & 255).abs_diff((rgb(b) >> s) & 255);
            a == b || apart(0).max(apart(8)).max(apart(16)) <= 32
        };
        let same = |i: usize| ch.get(i) == Some(&p.ch[i]) && co.get(i).is_some_and(|&c| near(c, p.co[i]));
        let bad = (0..p.ch.len()).filter(|&i| !same(i)).count();
        frames += 1;
        cells += p.ch.len();
        wrong += bad;
        if bad > 0 {
            worst.push((bad as f64 / p.ch.len() as f64, format!("{} t={}", f[0], f[1])));
        }
    }
    worst.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("{frames} frames, {wrong} of {cells} cells differ, in {} frames", worst.len());
    worst.iter().take(12).for_each(|(share, name)| println!("  {:6.2}%  {name}", share * 100.0));
    match worst.first() {
        Some((share, name)) if *share > 0.01 => Err(format!("{name} differs in over 1% of its cells").into()),
        _ => Ok(()),
    }
}

/// Scenes look up the nearest palette colour once per small colour range and keep the answer. The
/// first colour asked for decides it, so a frame depends on the frames before it. Asking for the
/// middle of the range instead makes frames depend on time alone, so all cores can draw them.
fn steady_colors(src: &str) -> String {
    const KEY: &str = "const k = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);";
    src.replace(KEY, &format!("{KEY} r = (r & 248) + 4; g = (g & 248) + 4; b = (b & 248) + 4;"))
}

/// Scenes look up the nearest palette colour once per small colour range and keep the answer. The
/// first colour asked for decides it, so a frame depends on the frames before it. Asking for the
/// middle of the range instead makes frames depend on time alone, so all cores can draw them.
fn steady_colors(src: &str) -> String {
    const KEY: &str = "const k = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);";
    src.replace(KEY, &format!("{KEY} r = (r & 248) + 4; g = (g & 248) + 4; b = (b & 248) + 4;"))
}

/// An @ on a pink tile, in the sizes Windows asks for.
fn icon() -> Vec<u8> {
    const SIZES: [u32; 4] = [16, 24, 32, 48];
    let (mut head, mut images) = (vec![0, 0, 1, 0, SIZES.len() as u8, 0], Vec::new());
    for n in SIZES {
        let glyph = Raster::new(&[Tile { glyph: '@' as u32, rgb: 0xffffff }], [n, n]);
        let mut ink = vec![0; (n * n) as usize];
        glyph.block(&[0], 1, (1, 1), &mut ink);
        let start = 6 + 16 * SIZES.len() + images.len();
        let info = [40, n, n * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
        info.iter().for_each(|v: &u32| images.extend(v.to_le_bytes()));
        for y in (0..n).rev() {
            for x in 0..n {
                let mix = |a: u32, b: u32, t: u32| (a * (255 - t) + b * t) / 255;
                let down = y * 255 / n;
                let [r, g, b] = [(0xff, 0xf0), (0x8c, 0x31), (0xcb, 0x8f)].map(|(top, low)| mix(top, low, down));
                // Coverage of the rounded corner, then the dark glyph on top.
                let side = |v: u32| (n as f32 / 2.0 - (v as f32 + 0.5 - n as f32 / 2.0).abs()).min(n as f32 * 0.28);
                let radius = n as f32 * 0.28;
                let edge = radius - (radius - side(x)).hypot(radius - side(y));
                let alpha = ((edge + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                let t = ink[(y * n + x) as usize] >> 8 & 255;
                images.extend([mix(b, 0x10, t) as u8, mix(g, 0, t) as u8, mix(r, 0x1c, t) as u8, alpha]);
            }
        }
        images.extend(vec![0; (n.div_ceil(32) * 4 * n) as usize]);
        head.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        head.extend(((6 + 16 * SIZES.len() + images.len() - start) as u32).to_le_bytes());
        head.extend((start as u32).to_le_bytes());
    }
    [head, images].concat()
}

/// The piece as it looks on a 1920 x 1080 monitor, scaled down.
fn thumb(lib: &Library, slug: &str) -> Res<Vec<u8>> {
    let (w, h) = (1920, 1080);
    let want = Want { w, h, fit: Fit::Auto, style: Style::default(), max_fps: 1, budget: Duration::ZERO };
    let screen = paint(&still(lib, slug, &want).map_err(|e| format!("{slug}: {e}"))?, w as usize, h as usize);
    let edge = |i: usize, n: usize, full: usize| i * full / n..(i + 1) * full / n;
    let mut small = Vec::with_capacity(thumbs::W * thumbs::H);
    for y in 0..thumbs::H {
        for x in 0..thumbs::W {
            let (mut sum, mut n) = ([0u32; 3], 0);
            for sy in edge(y, thumbs::H, h as usize) {
                for sx in edge(x, thumbs::W, w as usize) {
                    let p = screen[sy * w as usize + sx];
                    (0..3).for_each(|c| sum[c] += (p >> (16 - 8 * c)) & 255);
                    n += 1;
                }
            }
            small.push(sum.iter().fold(0, |p, s| (p << 8) | s / n));
        }
    }
    Ok(thumbs::encode(&small))
}

fn parse_size(size: &str) -> Res<(u32, u32)> {
    let (w, h) = size.split_once('x').ok_or("size is <w>x<h>")?;
    Ok((w.parse()?, h.parse()?))
}

fn record_all(size: &str, every: usize) -> Res<()> {
    let (w, h) = parse_size(size)?;
    let lib = library()?;
    let pieces: Vec<String> = lib.pieces().into_iter().step_by(every).collect();
    let next = AtomicUsize::new(0);
    let done = Mutex::new((Vec::new(), Vec::new()));
    std::thread::scope(|s| {
        // One at a time, as in the app: a recording uses every core by itself.
        for _ in 0..1 {
            s.spawn(|| {
                while let Some(slug) = pieces.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let clock = Instant::now();
                    let want = Want {
                        w,
                        h,
                        fit: Fit::Auto,
                        style: Style::default(),
                        max_fps: 15,
                        budget: Duration::from_secs(8),
                    };
                    let mut first = 0.0;
                    let made = record(&lib, slug, &want, |_| first = clock.elapsed().as_secs_f64()).and_then(|reel| {
                        let bytes = reel.to_bytes();
                        // The host refuses damaged reels, so a reel must pass its own check.
                        Reel::from_bytes(&bytes).ok_or("made an invalid reel".to_string())?;
                        Ok((clock.elapsed().as_secs_f64(), bytes.len(), reel.frames / reel.fps, reel.fps, slug, first))
                    });
                    let mut done = done.lock().unwrap();
                    match made {
                        Ok(row) => done.0.push(row),
                        Err(e) => done.1.push(format!("{slug}: {e}")),
                    }
                }
            });
        }
    });
    let (mut ok, failed) = done.into_inner().unwrap();
    println!("{} recorded, {} failed", ok.len(), failed.len());
    ok.sort_by(|a, b| a.0.total_cmp(&b.0));
    let n = ok.len();
    let at = |q: f64| (n as f64 * q) as usize;
    println!("seconds to record: median {:.1}, p90 {:.1}, slowest {:?}", ok[at(0.5)].0, ok[at(0.9)].0, ok[n - 1]);
    let mut first: Vec<f64> = ok.iter().map(|r| r.5).collect();
    first.sort_by(f64::total_cmp);
    println!(
        "seconds until it plays: median {:.2}, p90 {:.2}, slowest {:.2}",
        first[at(0.5)],
        first[at(0.9)],
        first[n - 1]
    );
    println!("shortest loop: {:?} s", ok.iter().map(|r| r.2).min());
    ok.sort_by_key(|r| r.1);
    println!("reel KB: median {}, p90 {}, largest {:?}", ok[at(0.5)].1 / 1024, ok[at(0.9)].1 / 1024, ok[n - 1]);
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed
            .join(
                "
",
            )
            .into())
    }
}

/// Draw the first frame of each piece at monitor size, four times smaller, in a row.
fn sheet(size: &str, out: &str, style: &str, pieces: &[&str]) -> Res<()> {
    const SHRINK: usize = 4;
    let (w, h) = parse_size(size)?;
    let (w, h) = (w as usize, h as usize);
    let lib = library()?;
    let (tw, th) = (w / SHRINK, h / SHRINK);
    let across = if w > h { 4 } else { 9 }.min(pieces.len());
    let (sw, sh) = (across * (tw + 8), pieces.len().div_ceil(across) * (th + 8));
    let mut img = vec![0xff00ffu32; sw * sh];
    for (n, slug) in pieces.iter().enumerate() {
        let style = Style::parse(style).ok_or("bad style")?;
        let want = Want { w: w as u32, h: h as u32, fit: Fit::Auto, style, max_fps: 5, budget: Duration::ZERO };
        let reel = still(&lib, slug, &want).map_err(|e| format!("{slug}: {e}"))?;
        let screen = paint(&reel, w, h);
        for y in 0..th {
            for x in 0..tw {
                let mut sum = [0u32; 3];
                for i in 0..SHRINK * SHRINK {
                    let p = screen[(y * SHRINK + i / SHRINK) * w + x * SHRINK + i % SHRINK];
                    (0..3).for_each(|c| sum[c] += (p >> (c * 8)) & 255);
                }
                let p = (0..3).fold(0, |a, c| a | (sum[c] / (SHRINK * SHRINK) as u32) << (c * 8));
                img[(n / across * (th + 8) + y) * sw + n % across * (tw + 8) + x] = p;
            }
        }
        println!("{slug}: {}x{} cells of {:?} px, {} tiles", reel.cols, reel.rows, reel.cell, reel.tiles.len());
    }
    let mut bmp = b"BM".to_vec();
    let head =
        [(54 + img.len() * 4) as u32, 0, 54, 40, sw as u32, (sh as u32).wrapping_neg(), 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
    head.iter().for_each(|v| bmp.extend(v.to_le_bytes()));
    img.iter().for_each(|p| bmp.extend(p.to_le_bytes()));
    fs::write(out, bmp)?;
    Ok(())
}

fn paint(reel: &Reel, w: usize, h: usize) -> Vec<u32> {
    let raster = Raster::new(&reel.tiles, reel.cell);
    let (cw, ch, cols) = (reel.cell[0] as usize, reel.cell[1] as usize, reel.cols as usize);
    let (mut screen, mut strip) = (vec![BG; w * h], vec![0; cols * cw * ch]);
    for (r, cells) in reel.first.chunks_exact(cols).enumerate() {
        raster.block(cells, cols, (cols, 1), &mut strip);
        for (i, &p) in strip.iter().enumerate() {
            let x = reel.origin[0] + (i % (cols * cw)) as i32;
            let y = reel.origin[1] + (r * ch + i / (cols * cw)) as i32;
            if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                screen[y as usize * w + x as usize] = p;
            }
        }
    }
    screen
}
