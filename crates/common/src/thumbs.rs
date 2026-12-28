//! Small pictures of every piece, in the order of the index: 32 colours, then one byte per pixel.
use crate::pack;

pub const W: usize = 144;
pub const H: usize = 81;
const COLORS: usize = 32;
const SIZE: usize = COLORS * 3 + W * H;

/// Reduce an `W` x `H` picture to its best 32 colours, by median cut.
pub fn encode(rgb: &[u32]) -> Vec<u8> {
    let channel = |p: u32, c: usize| (p >> (16 - 8 * c)) as u8;
    let mut boxes: Vec<Vec<u32>> = vec![rgb.to_vec()];
    while boxes.len() < COLORS {
        // Split the box with the widest channel, weighted by how many pixels it holds.
        let widest = boxes.iter().enumerate().flat_map(|(i, b)| {
            (0..3).map(move |c| {
                let (lo, hi) = b.iter().fold((255, 0), |(l, h), &p| (channel(p, c).min(l), channel(p, c).max(h)));
                (f64::from(hi.saturating_sub(lo)) * (b.len() as f64).sqrt(), i, c)
            })
        });
        let (score, i, c) = widest.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        if score <= 0.0 {
            break;
        }
        boxes[i].sort_by_key(|&p| channel(p, c));
        let middle = boxes[i].len() / 2;
        let upper = boxes[i].split_off(middle);
        boxes.push(upper);
    }
    let mean = |b: &Vec<u32>| {
        [0, 1, 2].map(|c| (b.iter().map(|&p| u32::from(channel(p, c))).sum::<u32>() / b.len() as u32) as u8)
    };
    let mut palette: Vec<[u8; 3]> = boxes.iter().filter(|b| !b.is_empty()).map(mean).collect();
    palette.sort_by_key(|p| p.iter().map(|&v| u32::from(v)).sum::<u32>());
    palette.resize(COLORS, [0; 3]);
    let nearest = |p: u32| {
        let far = |q: &[u8; 3]| (0..3).map(|c| (i32::from(q[c]) - i32::from(channel(p, c))).pow(2)).sum::<i32>();
        (0..COLORS).min_by_key(|&i| far(&palette[i])).unwrap() as u8
    };
    let mut out = palette.concat();
    out.extend(rgb.iter().map(|&p| nearest(p)));
    out
}

/// Pieces packed together. Smaller groups open faster, larger ones pack better.
const GROUP: usize = 32;

/// The file: group count, the packed size of each group, then the groups.
pub fn pack_all(thumbs: &[Vec<u8>]) -> Vec<u8> {
    let groups: Vec<_> = thumbs.chunks(GROUP).map(|g| pack::pack(&g.concat())).collect();
    let sizes = groups.iter().map(|g| g.len() as u32);
    let mut out: Vec<u8> = std::iter::once(groups.len() as u32).chain(sizes).flat_map(u32::to_le_bytes).collect();
    groups.iter().for_each(|g| out.extend(g));
    out
}

/// Opens one group at a time, so the whole set is never in memory.
pub struct Thumbs {
    file: &'static [u8],
    open: Option<(usize, Vec<u8>)>,
}

impl Thumbs {
    pub fn new(file: &'static [u8]) -> Thumbs {
        Thumbs { file, open: None }
    }

    /// One thumbnail as RGBA bytes.
    pub fn get(&mut self, index: usize) -> Option<Vec<u8>> {
        let group = index / GROUP;
        if self.open.as_ref().is_none_or(|o| o.0 != group) {
            let word = |i: usize| Some(u32::from_le_bytes(self.file.get(i * 4..i * 4 + 4)?.try_into().ok()?) as usize);
            let count = word(0)?;
            let start = (0..group).try_fold((count + 1) * 4, |at, g| Some(at + word(g + 1)?))?;
            let packed = self.file.get(start..start + word(group + 1)?)?;
            self.open = Some((group, pack::unpack(packed)?));
        }
        decode(&self.open.as_ref()?.1, index % GROUP)
    }
}

fn decode(all: &[u8], index: usize) -> Option<Vec<u8>> {
    let one = all.get(index * SIZE..(index + 1) * SIZE)?;
    let (palette, pixels) = one.split_at(COLORS * 3);
    let color = |&i: &u8| {
        let at = usize::from(i) % COLORS * 3;
        [palette[at], palette[at + 1], palette[at + 2], 255]
    };
    Some(pixels.iter().flat_map(color).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_opens() {
        let all: Vec<Vec<u8>> = (0..70).map(|i| encode(&vec![i * 0x010203; W * H])).collect();
        let mut t = Thumbs::new(pack_all(&all).leak());
        for i in [0, 69, 31, 32] {
            assert_eq!(t.get(i).unwrap()[..3], [i as u8, 2 * i as u8, 3 * i as u8]);
        }
        assert_eq!(t.get(70), None);
    }

    #[test]
    fn few_colours_survive_exactly() {
        let img: Vec<u32> = (0..W * H).map(|i| [0x102030, 0xff0000, 0x00ff80][i % 3]).collect();
        let back = decode(&encode(&img), 0).unwrap();
        for (p, b) in img.iter().zip(back.chunks(4)) {
            assert_eq!([(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255], b);
        }
    }
}
