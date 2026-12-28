//! Sample the source once per cell. Animation moves a highlight across the existing tiles.
//! A loop only needs two frame buffers while recording, and the normal player while on screen.
use super::Project;
use crate::{
    DOT, SQUARE,
    config::Fit,
    raster::bitmap_info,
    reel::{Reel, Tile, encode_delta},
    style::Look,
};
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::{Foundation::SIZE, Graphics::Gdi::*};

struct Cell {
    phase: u32,
    tiles: [u16; 3],
}

impl Project {
    /// A frame rate of zero asks for just the first frame, e.g. for a gallery card.
    pub fn render(&self, width: u32, height: u32, fit: Fit, fps: u32) -> Reel {
        let style = &self.style;
        let chars = if style.chars.is_empty() { style.look.chars().unwrap_or("") } else { &style.chars };
        let ramp: Vec<_> = chars.chars().map(u32::from).collect();
        let short = width.min(height) as f32;
        let pitch = short * 200.0 / style.density as f32;
        let square = ramp.is_empty();
        // Bound very wide multi-screen canvases too. Normal layouts stay below 150,000 cells.
        let min_pitch =
            (width as f32 * height as f32 / 160_000.).sqrt().ceil().max((width.max(height) as f32 / 4096.).ceil());
        let cw = if square { (pitch / 178.).round().max(3.) } else { (pitch / 128.).round().max(5.) };
        let cw = cw.max(min_pitch).min(300.);
        let ch = if square { cw } else { (cw / 0.602).round() };
        let cell = [cw as u32, ch as u32];
        let (cols, rows) = (width.div_ceil(cell[0]), height.div_ceil(cell[1]));
        let origin = [
            (width as i32 - (cols * cell[0]) as i32).div_euclid(2),
            (height as i32 - (rows * cell[1]) as i32).div_euclid(2),
        ];
        let fps = fps.min(24);
        let frames = if self.motion == 0 || fps == 0 { 1 } else { (fps * 500 / style.speed).max(2) };
        let mut reel = Reel { cols, rows, cell, origin, fps: fps.max(1), frames, ..Reel::default() };
        let mut ids = HashMap::new();
        let mut id = |tile| {
            *ids.entry(tile).or_insert_with(|| {
                let i = reel.tiles.len();
                reel.tiles.push(tile);
                i as u16
            })
        };
        let mask = caption(self, cols, rows, cw / ch);
        let aspect = width as f32 / height as f32;
        let mut cells = Vec::with_capacity((cols * rows) as usize);
        for j in 0..rows {
            let y = (j as f32 + 0.5) / rows as f32;
            for i in 0..cols {
                let x = (i as f32 + 0.5) / cols as f32;
                let rgb = self.sample(x, y, aspect, fit);
                let mut tone = (rgb[0] * 0.26 + rgb[1] * 0.62 + rgb[2] * 0.12) / 255.;
                if self.invert && self.source != 2 {
                    tone = 1. - tone;
                }
                tone = ((tone - 0.5) * (1. + style.contrast as f32 / 65.) + 0.5) * self.brightness as f32 / 100.;
                let letter = mask.get(cells.len()).copied().unwrap_or(0) as f32 / 255.;
                tone = tone.clamp(0., 1.) * (1. - letter) + letter;
                let phase = match self.motion {
                    1 => x * 0.8 + y * 0.2,
                    2 => ((x - 0.5) * aspect).hypot(y - 0.5) * 1.25,
                    3 => y + (i.wrapping_mul(2654435769) >> 16) as f32 / 65536.,
                    _ => 0.,
                };
                let phase = (phase.fract() * frames as f32) as u32;
                let tile = |boost: f32| {
                    let value = (tone + boost * tone.sqrt()).min(1.);
                    let glyph = if value < 0.035 {
                        32
                    } else if !square {
                        ramp[((value * ramp.len() as f32) as usize).min(ramp.len() - 1)]
                    } else if style.look == Look::Dither {
                        const ORDER: [u32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
                        if value * 16. > ORDER[((j % 4) * 4 + i % 4) as usize] as f32 { SQUARE + 100 } else { 32 }
                    } else {
                        let base = if style.look == Look::Squares { SQUARE } else { DOT };
                        base + ((value.sqrt() * 15.).round() * style.dot_size as f32 / 7.5).clamp(5., 140.) as u32
                    };
                    let color = match self.palette {
                        1 => [255., 95., 176.],
                        2 => [90., 193., 255.],
                        3 => [255., 163., 51.],
                        4 => [66., 244., 178.],
                        5 => [255.; 3],
                        _ if self.invert => rgb.map(|c| 255. - c),
                        _ => rgb,
                    };
                    // Eight values per channel keep even the densest character set within u16.
                    let light = color.map(|c| {
                        let c = if self.palette == 0 { c * 1.35 + 26. } else { c * (0.36 + 0.64 * value) };
                        let c = if self.source == 2 && self.palette == 0 { 190. } else { c };
                        let white = if self.source == 2 { boost } else { letter * 0.68 + boost };
                        let c = c + (255. - c) * white.min(1.);
                        (c.clamp(0., 255.) * 7. / 255.).round() as u32 * 255 / 7
                    });
                    let rgb = if glyph == 32 { 0 } else { light[0] << 16 | light[1] << 8 | light[2] };
                    id(Tile { glyph, rgb })
                };
                let mut tile = tile;
                let tiles = if frames == 1 { [tile(0.); 3] } else { [0., 0.17, 0.36].map(tile) };
                cells.push(Cell { phase, tiles });
            }
        }
        let draw = |frame: u32, out: &mut Vec<u16>| {
            out.clear();
            out.extend(cells.iter().map(|c| {
                let d = (frame + frames - c.phase) % frames;
                let level = if frames == 1 || d * 8 >= frames {
                    0
                } else if d * 24 < frames || d * 12 >= frames {
                    1
                } else {
                    2
                };
                c.tiles[level]
            }));
        };
        draw(0, &mut reel.first);
        if frames == 1 {
            reel.deltas.push(0);
            return reel;
        }
        let mut prev = reel.first.clone();
        let mut next = Vec::with_capacity(prev.len());
        for frame in 1..frames {
            draw(frame, &mut next);
            encode_delta(&prev, &next, &mut reel.deltas);
            std::mem::swap(&mut prev, &mut next);
        }
        encode_delta(&prev, &reel.first, &mut reel.deltas);
        reel
    }

    fn sample(&self, x: f32, y: f32, aspect: f32, fit: Fit) -> [f32; 3] {
        let u = (x - 0.5) * aspect;
        match self.source {
            0 => {
                let d = u.hypot(y - 0.43);
                let hills = |v: f32| 0.058 * (v * 11.).sin() + 0.03 * (v * 19.).cos() + 0.012 * (v * 49.).sin();
                let glow = (1. - d * 1.35).max(0.).powi(2);
                if y > 0.79 + hills(u - 0.8) {
                    return [12., 12., 32.];
                }
                if y > 0.67 + hills(u + 0.7) {
                    return [44., 30., 79.];
                }
                if y > 0.56 + hills(u) {
                    return [106. + glow * 80., 46., 108.];
                }
                if d < 0.164 && (y < 0.45 || (y * 65.).fract() > 0.22) {
                    return [255., 243. - (y - 0.28) * 325., 130.];
                }
                let band = (y * 1.9).min(1.);
                [19. + band * 160. + glow * 145., 9. + band * 45. + glow * 95., 46. + band * 110.]
            }
            1 => {
                let mut v = 0_f32;
                for layer in 0..5 {
                    let k = layer as f32;
                    let line = 0.5 + 0.18 * (u * 5. + k * 0.55).sin() + 0.065 * (u * 12. - k * 0.32).cos();
                    v += 0.012 / ((y - line).abs() + 0.013);
                }
                [v * 104., v * 204., 48. + v * 232.]
            }
            3 if let Some(img) = &self.image => {
                let (w, h) = (img.width as f32, img.height as f32);
                let scale = if fit == Fit::Whole { (aspect / w).min(1. / h) } else { (aspect / w).max(1. / h) };
                let coord = |p: f32, span: f32| {
                    let anchor = if span < 1. { self.focus as f32 / 100. } else { 0.5 };
                    p * span + (1. - span) * anchor
                };
                let (sx, sy) = (coord(x, aspect / (w * scale)), coord(y, 1. / (h * scale)));
                if !(0.0..1.0).contains(&sx) || !(0.0..1.0).contains(&sy) {
                    return [0.; 3];
                }
                let at = (sy * h) as usize * img.width + (sx * w) as usize;
                img.rgb[at].map(f32::from)
            }
            _ => [0.; 3],
        }
    }
}

/// Draw the lettering into a small top-down mask, with room for ascenders and descenders.
fn caption(p: &Project, cols: u32, rows: u32, ratio: f32) -> Vec<u8> {
    if p.caption.trim().is_empty() {
        return Vec::new();
    }
    let text: Vec<_> = p.caption.encode_utf16().collect();
    let (w, h) = (cols as i32, rows as i32);
    let mut mask = Vec::new();
    // SAFETY: bits is read only after the GDI commands finish and before deleting the bitmap.
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return mask;
        }
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &bitmap_info(w, h), DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bits.is_null() {
            SelectObject(dc, bitmap);
            PatBlt(dc, 0, 0, w, h, BLACKNESS);
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as i32);
            let mut size = (h as f32 * (0.09 + 0.006 * p.size as f32)).max(4.);
            for _ in 0..3 {
                let font = CreateFontW(
                    -(size as i32),
                    (size * 0.5 / ratio) as i32,
                    0,
                    0,
                    FW_BOLD as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.into(),
                    OUT_TT_PRECIS.into(),
                    CLIP_DEFAULT_PRECIS.into(),
                    ANTIALIASED_QUALITY.into(),
                    DEFAULT_PITCH.into(),
                    windows_sys::w!("Segoe UI"),
                );
                let old = SelectObject(dc, font);
                let mut extent = SIZE::default();
                GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut extent);
                let fits = extent.cx <= w * 94 / 100 || size <= 3.;
                if fits {
                    let top = (h - extent.cy).max(0) * p.position as i32 / 100;
                    TextOutW(dc, (w - extent.cx) / 2, top, text.as_ptr(), text.len() as i32);
                }
                SelectObject(dc, old);
                DeleteObject(font);
                if fits {
                    break;
                }
                size = (size * w as f32 * 0.88 / extent.cx as f32).max(2.);
            }
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), (w * h) as usize);
            mask.extend(pixels.iter().map(|&c| c as u8));
        }
        DeleteDC(dc);
        DeleteObject(bitmap);
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_motion_closes_in_both_orientations() {
        for motion in 0..4 {
            let p = Project { motion, ..Project::default() };
            for (w, h) in [(1920, 1080), (1080, 1920)] {
                let r = p.render(w, h, Fit::Auto, 15);
                assert_eq!(r.frames == 1, motion == 0);
                assert_eq!(r.deltas.len() > r.frames as usize, motion != 0);
                assert!(r.deltas.len() < 2_000_000);
                assert_eq!(Reel::from_bytes(&r.to_bytes()), Some(r));
            }
        }
    }
    #[test]
    fn caption_works_without_a_photo() {
        let p = Project { source: 2, caption: "Hello".into(), ..Project::default() };
        let moving = p.render(1920, 1080, Fit::Auto, 15);
        assert!(moving.deltas.len() > moving.frames as usize);
        let r = p.render(1080, 1920, Fit::Auto, 0);
        assert!(r.first.iter().filter(|&&id| r.tiles[id as usize].glyph != 32).count() > 60);
    }
}
