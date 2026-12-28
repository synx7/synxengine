//! The window background: a pink glow from below, a field of ASCII dots, and the header line
//! that bends around the navigation. It is painted once, so it costs nothing after that.
use rune::Pixels;

const BG: [f32; 3] = [4.0, 0.0, 3.0];
const GLOW: [f32; 3] = [226.0, 38.0, 132.0];
const LINE: [f32; 3] = [255.0, 115.0, 187.0];
const PITCH: usize = 6;

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `line` is the height of the header line, and `notch` the half width of its raised middle.
pub fn paint(w: usize, h: usize, line: f32, notch: f32) -> Pixels {
    let mut rgba = Vec::with_capacity(w * h * 4);
    let middle = w as f32 / 2.0;
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let side = (fx - middle).abs();
            let (gx, gy) = ((fx - middle) / w as f32, (h as f32 * 1.12 - fy) / h as f32);
            let mut glow = (1.0 - (gx * gx * 1.7 + gy * gy).sqrt() / 0.95).max(0.0).powf(2.2) * 0.75;

            // Dots sit on a grid. Two slow waves decide which of them show.
            if x % PITCH < 2 && y % PITCH < 2 {
                let (cx, cy) = ((x / PITCH * PITCH) as f32, (y / PITCH * PITCH) as f32);
                let wave = (cx * 0.011 + (cy * 0.017).sin() * 1.6).sin() + (cy * 0.02 - cx * 0.006).cos();
                glow += smooth(0.5, 1.9, wave) * 0.3 * smooth(h as f32, 0.0, cy);
            }

            let rise = smooth(notch + 58.0, notch, side);
            let slope = 6.0 * (line - 6.0) / 58.0 * rise * (1.0 - rise);
            let off = (fy - (line - (line - 6.0) * rise)).abs() / (1.0 + slope * slope).sqrt();
            let edge = (1.0 - off).max(0.0) * 0.2 * smooth(0.0, 160.0, fx.min(w as f32 - fx));

            // A little noise hides the steps between the few dark shades a screen can show.
            let noise = ((x * 7 + y * 13) ^ (x * y)) as u8 as f32 / 255.0 - 0.5;
            for c in 0..3 {
                let v = BG[c] + (GLOW[c] - BG[c]) * glow.min(1.0);
                rgba.push((v + (LINE[c] - v) * edge + noise).clamp(0.0, 255.0) as u8);
            }
            rgba.push(255);
        }
    }
    Pixels::from_rgba(w as u32, h as u32, rgba)
}
