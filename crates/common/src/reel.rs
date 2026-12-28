//! A reel is one recorded loop: a full first frame, then only the cells that change.
//! Playing one costs a few varint reads and small blits per frame, and no script engine.

pub const VERSION: u32 = 2;
const MAGIC: &[u8; 4] = b"AWR1";

/// What one cell shows: a code point (or `DOT` + level) in a colour.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Tile {
    pub glyph: u32,
    pub rgb: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reel {
    pub fps: u32,
    pub cols: u32,
    pub rows: u32,
    /// Cell size in pixels, and where cell 0,0 sits on the monitor (negative when cropped).
    pub cell: [u32; 2],
    pub origin: [i32; 2],
    pub tiles: Vec<Tile>,
    pub frames: u32,
    /// Frame 0 in full.
    pub first: Vec<u16>,
    /// `frames` deltas. Delta i turns frame i into frame i + 1, and the last one returns to frame 0.
    pub deltas: Vec<u8>,
}

fn put(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn get(b: &[u8], at: &mut usize) -> Option<u32> {
    let (mut v, mut shift) = (0u32, 0);
    loop {
        let x = *b.get(*at)?;
        *at += 1;
        v |= u32::from(x & 0x7f).checked_shl(shift)?;
        if x < 0x80 {
            return Some(v);
        }
        shift += 7;
    }
}

/// Append the changes from `a` to `b`: a run count, then (skip, length, tiles) runs.
pub fn encode_delta(a: &[u16], b: &[u16], out: &mut Vec<u8>) {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < a.len() {
        if a[i] == b[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < a.len() && a[i] != b[i] {
            i += 1;
        }
        runs.push((start, i));
    }
    put(out, runs.len() as u32);
    let mut at = 0;
    for (s, e) in runs {
        put(out, (s - at) as u32);
        put(out, (e - s) as u32);
        b[s..e].iter().for_each(|&t| put(out, u32::from(t)));
        at = e;
    }
}

/// Apply the delta at `*at` and move `*at` past it. `changed(start, end)` gets each run of cells.
pub fn apply_delta(
    deltas: &[u8],
    at: &mut usize,
    cells: &mut [u16],
    mut changed: impl FnMut(usize, usize),
) -> Option<()> {
    let mut pos = 0usize;
    for _ in 0..get(deltas, at)? {
        pos += get(deltas, at)? as usize;
        let end = pos + get(deltas, at)? as usize;
        for c in cells.get_mut(pos..end)? {
            *c = get(deltas, at)? as u16;
        }
        changed(pos, end);
        pos = end;
    }
    Some(())
}

impl Reel {
    pub fn to_bytes(&self) -> Vec<u8> {
        let head = [
            self.fps,
            self.cols,
            self.rows,
            self.cell[0],
            self.cell[1],
            self.origin[0] as u32,
            self.origin[1] as u32,
            self.frames,
            self.tiles.len() as u32,
        ];
        let mut o = MAGIC.to_vec();
        head.iter().for_each(|v| o.extend(v.to_le_bytes()));
        for t in &self.tiles {
            o.extend(t.glyph.to_le_bytes());
            o.extend(t.rgb.to_le_bytes());
        }
        self.first.iter().for_each(|c| o.extend(c.to_le_bytes()));
        o.extend(&self.deltas);
        o
    }

    /// Reads and fully checks a reel, so a damaged cache file cannot break playback.
    pub fn from_bytes(b: &[u8]) -> Option<Reel> {
        let word = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
        if b.get(..4)? != MAGIC {
            return None;
        }
        let h = (0..9).map(|i| word(4 + i * 4)).collect::<Option<Vec<_>>>()?;
        let (cols, rows, n) = (h[1], h[2], h[8] as usize);
        let sizes_ok = (1..=8192).contains(&cols) && (1..=8192).contains(&rows);
        let cell_ok = (1..=512).contains(&h[3]) && (1..=512).contains(&h[4]);
        if !sizes_ok || !cell_ok || !(1..=240).contains(&h[0]) || !(1..=65536).contains(&n) {
            return None;
        }
        let tiles = (0..n)
            .map(|i| Some(Tile { glyph: word(40 + i * 8)?, rgb: word(44 + i * 8)? }))
            .collect::<Option<Vec<_>>>()?;
        let (at, cells) = (40 + n * 8, (cols * rows) as usize);
        let first = b.get(at..at + cells * 2)?.chunks_exact(2);
        let r = Reel {
            fps: h[0],
            cols,
            rows,
            cell: [h[3], h[4]],
            origin: [h[5] as i32, h[6] as i32],
            tiles,
            frames: h[7],
            first: first.map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
            deltas: b[at + cells * 2..].to_vec(),
        };
        // Play it once: every tile must exist, and the last delta must return to the first frame.
        let valid = |s: &[u16]| s.iter().all(|&t| usize::from(t) < n);
        let (mut state, mut pos, mut runs) = (r.first.clone(), 0, Vec::new());
        let mut good = r.frames > 0 && valid(&state);
        for _ in 0..r.frames {
            runs.clear();
            apply_delta(&r.deltas, &mut pos, &mut state, |s, e| runs.push((s, e)))?;
            good &= runs.iter().all(|&(s, e)| valid(&state[s..e]));
        }
        (good && state == r.first && pos == r.deltas.len()).then_some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Reel {
        let frames = [vec![0u16, 1, 2, 300, 0, 0], vec![0, 2, 2, 300, 0, 1], vec![1, 2, 2, 3, 0, 1]];
        let mut deltas = Vec::new();
        for i in 0..3 {
            encode_delta(&frames[i], &frames[(i + 1) % 3], &mut deltas);
        }
        Reel {
            fps: 20,
            cols: 3,
            rows: 2,
            cell: [20, 33],
            origin: [-4, 7],
            tiles: (0..301).map(|i| Tile { glyph: i, rgb: i * 7 }).collect(),
            frames: 3,
            first: frames[0].clone(),
            deltas,
        }
    }

    #[test]
    fn a_reel_survives_a_round_trip_and_loops() {
        let r = sample();
        assert_eq!(Reel::from_bytes(&r.to_bytes()), Some(r));
    }

    #[test]
    fn damaged_reels_are_rejected() {
        let good = sample().to_bytes();
        for cut in 0..good.len() {
            assert_eq!(Reel::from_bytes(&good[..cut]), None, "cut at {cut}");
        }
        for i in 0..good.len() {
            let mut b = good.clone();
            b[i] ^= 0xff;
            let _ = Reel::from_bytes(&b); // must not panic
        }
    }
}
