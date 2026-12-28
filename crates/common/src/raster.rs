//! Turns tiles into pixels. Each glyph is stored once as 17-level coverage and coloured while it
//! is drawn, so a glyph in 60 colours costs one small bitmap.
use crate::{BG, DOT, SQUARE, reel::Tile};
use std::{collections::HashMap, ptr::null_mut};
use windows_sys::Win32::Graphics::Gdi::*;

const STEPS: u32 = 16;

pub struct Raster {
    w: usize,
    h: usize,
    masks: Vec<u8>,
    /// Per tile: offset into `masks`, and colour.
    tiles: Vec<(u32, Ink)>,
    avx2: bool,
}

/// A colour as steps from the background. Red and blue share one word and green has its own, so
/// two multiplications blend a pixel.
#[derive(Clone, Copy)]
struct Ink {
    red_blue: u32,
    green: u32,
}

impl Ink {
    fn new(rgb: u32) -> Ink {
        let step = |mask: u32| (rgb & mask).wrapping_sub(BG & mask);
        Ink { red_blue: step(0xff00ff), green: step(0xff00) }
    }

    /// `m` sixteenths of the way from the background to this colour.
    #[inline(always)]
    fn at(self, m: u8) -> u32 {
        let mix = |step: u32, mask: u32, half: u32| {
            (((BG & mask) * STEPS + half).wrapping_add(step.wrapping_mul(u32::from(m))) / STEPS) & mask
        };
        mix(self.red_blue, 0xff00ff, 0x80008) | mix(self.green, 0xff00, 0x800)
    }
}

impl Raster {
    pub fn new(tiles: &[Tile], cell: [u32; 2]) -> Raster {
        let (w, h) = (cell[0] as usize, cell[1] as usize);
        let mut r = Raster { w, h, masks: Vec::new(), tiles: Vec::with_capacity(tiles.len()), avx2: avx2() };
        let mut glyphs = HashMap::new();
        let mut font = None;
        for t in tiles {
            let mask = *glyphs.entry(t.glyph).or_insert_with(|| {
                let at = r.masks.len() as u32;
                let shape = drawn(t.glyph, w, h);
                r.masks.extend(shape.unwrap_or_else(|| font.get_or_insert_with(|| Font::new(w, h)).mask(t.glyph)));
                at
            });
            r.tiles.push((mask, Ink::new(t.rgb)));
        }
        r.masks.shrink_to_fit();
        r
    }

    /// Draw a block of cells into `out`, which is as wide as the block. `cells` starts at the first
    /// cell of the block, `cols` is the width of the whole grid, and `size` is that of the block.
    pub fn block(&self, cells: &[u16], cols: usize, size: (usize, usize), out: &mut [u32]) {
        #[cfg(target_arch = "x86_64")]
        if self.avx2 {
            // SAFETY: the processor was asked.
            return unsafe { self.block_avx2(cells, cols, size, out) };
        }
        self.draw(cells, cols, size, out);
    }

    /// The same code, compiled for eight pixels at a time instead of four.
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn block_avx2(&self, cells: &[u16], cols: usize, size: (usize, usize), out: &mut [u32]) {
        self.draw(cells, cols, size, out);
    }

    #[inline(always)]
    fn draw(&self, cells: &[u16], cols: usize, (across, down): (usize, usize), out: &mut [u32]) {
        let stride = across * self.w;
        for (row, line) in out.chunks_exact_mut(stride * self.h).take(down).enumerate() {
            for (i, &c) in cells[row * cols..][..across].iter().enumerate() {
                let (mask, ink) = self.tiles[usize::from(c)];
                let mask = &self.masks[mask as usize..][..self.w * self.h];
                for (y, from) in mask.chunks_exact(self.w).enumerate() {
                    let to = &mut line[y * stride + i * self.w..][..self.w];
                    for (d, &m) in to.iter_mut().zip(from) {
                        *d = ink.at(m);
                    }
                }
            }
        }
    }
}

/// Share of its cell that a glyph covers.
pub fn ink(glyph: u32) -> f32 {
    let r = Raster::new(&[Tile { glyph, rgb: 0xffffff }], [16, 26]);
    r.masks.iter().map(|&m| f32::from(m)).sum::<f32>() / (16.0 * 26.0 * 16.0)
}

fn avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    return is_x86_feature_detected!("avx2");
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// Coverage from an inside test, 4 x 4 samples per pixel. Coordinates run 0..1 over the cell.
fn sample(w: usize, h: usize, inside: impl Fn(f32, f32) -> bool) -> Vec<u8> {
    let mut m = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let hits = (0..16).filter(|s| {
                let (dx, dy) = ((s % 4) as f32 * 0.25 + 0.125, (s / 4) as f32 * 0.25 + 0.125);
                inside((x as f32 + dx) / w as f32, (y as f32 + dy) / h as f32)
            });
            m.push(hits.count() as u8);
        }
    }
    m
}

/// Glyphs drawn as shapes: dots, block elements and Braille. Fonts leave gaps between these.
fn drawn(glyph: u32, w: usize, h: usize) -> Option<Vec<u8>> {
    // Quadrants as bits: 1 upper left, 2 upper right, 4 lower left, 8 lower right.
    const QUADS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
    // Braille bit order: 1 2 3 7 down the left column, 4 5 6 8 down the right.
    const BRAILLE: [[u8; 4]; 2] = [[0, 1, 2, 6], [3, 4, 5, 7]];
    Some(match glyph {
        0x20 | 0xa0 => vec![0; w * h],
        0x2580 => sample(w, h, |_, y| y < 0.5),
        0x2581..=0x2588 => sample(w, h, |_, y| y >= 1.0 - (glyph - 0x2580) as f32 / 8.0),
        0x2589..=0x258f => sample(w, h, |x, _| x < (0x2590 - glyph) as f32 / 8.0),
        0x2590 => sample(w, h, |x, _| x >= 0.5),
        // Light, medium and dark shade. The font draws nothing for these in small cells.
        0x2591..=0x2593 => {
            let unit = (w / 8).max(1);
            let on = |x: usize, y: usize| match glyph {
                0x2591 => y.is_multiple_of(2) && x.is_multiple_of(2),
                0x2592 => (x + y).is_multiple_of(2),
                _ => y % 2 == 1 || (x + y / 2) % 2 == 1,
            };
            (0..w * h).map(|i| if on(i % w / unit, i / w / unit) { STEPS as u8 } else { 0 }).collect()
        }
        0x2594 => sample(w, h, |_, y| y < 0.125),
        0x2595 => sample(w, h, |x, _| x >= 0.875),
        0x2596..=0x259f => {
            let q = QUADS[glyph as usize - 0x2596];
            sample(w, h, |x, y| (q >> (u8::from(x >= 0.5) + 2 * u8::from(y >= 0.5))) & 1 == 1)
        }
        0x2800..=0x28ff => {
            let bits = glyph - 0x2800;
            let (cw, ch) = (w as f32, h as f32);
            let r = (cw / 2.0).min(ch / 4.0) * 0.38;
            sample(w, h, |x, y| {
                let (c, l) = ((x * 2.0) as usize, (y * 4.0) as usize);
                let (dx, dy) = ((x - c as f32 * 0.5 - 0.25) * cw, (y - l as f32 * 0.25 - 0.125) * ch);
                (bits >> BRAILLE[c][l]) & 1 == 1 && dx * dx + dy * dy <= r * r
            })
        }
        g if g >= SQUARE => {
            let r = (g & 0xff) as f32 / 200.0;
            sample(w, h, |x, y| (x - 0.5).abs() <= r && (y - 0.5).abs() <= r)
        }
        g if g >= DOT => {
            let r = (g & 0xff) as f32 / 200.0;
            sample(w, h, |x, y| (x - 0.5) * (x - 0.5) + (y - 0.5) * (y - 0.5) <= r * r)
        }
        _ => return None,
    })
}

/// Consolas through GDI. Every Windows has both, so the exe carries no font code.
struct Font {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    text: HFONT,
    lines: HFONT,
    w: usize,
    h: usize,
}

impl Font {
    fn new(w: usize, h: usize) -> Font {
        let face: Vec<u16> = "Consolas\0".encode_utf16().collect();
        let make = |em: f32| unsafe {
            CreateFontW(
                -(em.round() as i32),
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_TT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(ANTIALIASED_QUALITY),
                u32::from(FIXED_PITCH),
                face.as_ptr(),
            )
        };
        // Consolas advances 0.55 em. Box drawing uses the size that fills the cell width,
        // so lines join. Text is capped so descenders stay inside the cell.
        let full = w as f32 / 0.5498;
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let mut bits = null_mut();
            let info = bitmap_info(w as i32, h as i32);
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            assert!(!bits.is_null(), "no memory for a glyph bitmap");
            SelectObject(dc, bitmap);
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as i32);
            Font { dc, bitmap, bits: bits.cast(), text: make(full.min(h as f32 / 0.97)), lines: make(full), w, h }
        }
    }

    fn mask(&self, glyph: u32) -> Vec<u8> {
        let mut buf = [0u16; 2];
        let s = char::from_u32(glyph).unwrap_or(' ').encode_utf16(&mut buf);
        let lines = (0x2500..0x2600).contains(&glyph);
        // SAFETY: `bits` is the w * h DIB section that lives as long as `self`.
        unsafe {
            let px = std::slice::from_raw_parts_mut(self.bits, self.w * self.h);
            px.fill(0);
            SelectObject(self.dc, if lines { self.lines } else { self.text });
            let mut size = std::mem::zeroed();
            GetTextExtentPoint32W(self.dc, s.as_ptr(), s.len() as i32, &mut size);
            let x = (self.w as i32 - size.cx) / 2;
            // Lines meet the cells above and below, so they are centred. Text stands on a baseline
            // that leaves just enough room for descenders and brackets.
            let y = if lines {
                (self.h as i32 - size.cy) / 2
            } else {
                let mut m = std::mem::zeroed();
                GetTextMetricsW(self.dc, &mut m);
                let em = m.tmHeight - m.tmInternalLeading;
                self.h as i32 - (em as f32 * 0.21).round() as i32 - m.tmAscent
            };
            TextOutW(self.dc, x, y, s.as_ptr(), s.len() as i32);
            GdiFlush();
            px.iter().map(|p| ((((p >> 8) & 255) * STEPS + 127) / 255) as u8).collect()
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
            DeleteObject(self.text);
            DeleteObject(self.lines);
        }
    }
}

/// A top-down 32-bit image.
pub fn bitmap_info(w: i32, h: i32) -> BITMAPINFO {
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_cover_what_their_shape_says() {
        assert_eq!(ink(' ' as u32), 0.0);
        assert_eq!(ink('█' as u32), 1.0);
        assert!((ink('▄' as u32) - 0.5).abs() < 0.01);
        for (shade, share) in [('░', 0.25), ('▒', 0.5), ('▓', 0.75)] {
            assert!((ink(shade.into()) - share).abs() < 0.04, "{shade} covers {}", ink(shade.into()));
        }
        assert!((ink('▟' as u32) - 0.75).abs() < 0.01);
        assert!((ink('▘' as u32) - 0.25).abs() < 0.01);
        assert!(ink(DOT + 20) < ink(DOT + 60) && ink(DOT + 60) < ink(SQUARE + 60));
        assert!((ink(DOT + 100) - 0.785).abs() < 0.01 && ink(SQUARE + 100) == 1.0);
        assert!(ink('⣿' as u32) > ink('⠁' as u32) * 7.0);
        assert!((0.05..0.6).contains(&ink('W' as u32)), "Consolas draws text");
    }

    /// A character that comes out empty leaves holes in the picture.
    #[test]
    fn every_look_draws_all_its_characters_at_every_size() {
        for chars in crate::style::Look::ALL.into_iter().filter_map(|l| l.chars()) {
            for w in 5..=40 {
                let cell = [w, (w as f32 / 0.602).round() as u32];
                for c in chars.chars() {
                    let r = Raster::new(&[Tile { glyph: c.into(), rgb: 0xffffff }], cell);
                    let ink = r.masks.iter().map(|&m| u32::from(m)).sum::<u32>();
                    assert!(ink > 0, "{c} is empty in a cell of {cell:?}");
                }
            }
        }
    }

    #[test]
    fn blending_rounds_each_channel_on_its_own() {
        for rgb in [0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0x123456, 0x0a080c] {
            for m in 0..=STEPS {
                let want = [0, 8, 16].iter().fold(0, |p, s| {
                    let (a, b) = ((BG >> s) & 255, (rgb >> s) & 255);
                    p | (((a * (STEPS - m) + b * m + STEPS / 2) / STEPS) << s)
                });
                assert_eq!(Ink::new(rgb).at(m as u8), want, "{rgb:06x} at {m}");
            }
        }
    }

    #[test]
    fn full_ink_is_the_tile_colour() {
        let r = Raster::new(&[Tile { glyph: '█' as u32, rgb: 0x123456 }, Tile { glyph: 32, rgb: 0x123456 }], [2, 2]);
        let mut out = [0; 8];
        r.block(&[0, 1], 2, (2, 1), &mut out);
        assert_eq!(out, [0x123456, 0x123456, BG, BG, 0x123456, 0x123456, BG, BG]);
    }
}
