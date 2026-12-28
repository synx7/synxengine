//! Live Create preview. Jobs carry shared photo pixels and are discarded when superseded.
use common::{
    config::Fit,
    project::Project,
    raster::Raster,
    reel::{Reel, apply_delta},
    thumbs,
};
use rune::Pixels;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

#[derive(Clone)]
pub struct Job {
    pub art: Project,
    pub fit: Fit,
    pub fps: u32,
    pub size: (u32, u32),
}

/// Play at most one loop. Between edits only the displayed pixels remain, with no timer.
pub fn start(out: Pixels) -> Sender<Job> {
    let (tx, rx) = channel::<Job>();
    std::thread::spawn(move || {
        let mut next = rx.recv();
        'jobs: while let Ok(mut job) = next {
            while let Ok(newer) = rx.try_recv() {
                job = newer
            }
            let (w, h) = job.size;
            let reel = job.art.render(w * 2, h * 2, job.fit, job.fps);
            drop(job);
            let mut preview = Preview::new(reel);
            let wait = Duration::from_secs_f64(1. / preview.reel.fps as f64);
            let mut at = 0;
            for frame in 0..preview.reel.frames {
                if frame > 0 {
                    match rx.recv_timeout(wait) {
                        Err(RecvTimeoutError::Timeout) if super::minimised() => break,
                        Err(RecvTimeoutError::Timeout) => {}
                        Ok(new) => {
                            next = Ok(new);
                            continue 'jobs;
                        }
                        Err(_) => return,
                    }
                    let reel = &mut preview.reel;
                    _ = apply_delta(&reel.deltas, &mut at, &mut reel.first, |_, _| {});
                }
                out.set(w, h, preview.frame(w, h, 2));
            }
            drop(preview);
            next = rx.recv();
        }
    });
    tx
}

pub fn thumbnail(id: &str) -> Option<Vec<u8>> {
    let (w, h) = (thumbs::W as u32, thumbs::H as u32);
    let r = Project::load(id)?.render(w * 4, h * 4, Fit::Auto, 0);
    Some(Preview::new(r).frame(w, h, 4))
}

struct Preview {
    reel: Reel,
    raster: Raster,
    buffer: Vec<u32>,
}

impl Preview {
    fn new(reel: Reel) -> Self {
        let raster = Raster::new(&reel.tiles, reel.cell);
        let buffer = vec![0; (reel.cols * reel.rows * reel.cell[0] * reel.cell[1]) as usize];
        Self { reel, raster, buffer }
    }
    // Downsample a real raster instead of asking the system font for two-pixel letters.
    fn frame(&mut self, w: u32, h: u32, scale: u32) -> Vec<u8> {
        let r = &self.reel;
        self.raster.block(&r.first, r.cols as usize, (r.cols as usize, r.rows as usize), &mut self.buffer);
        let stride = r.cols * r.cell[0];
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let base = (y * scale + r.origin[1].unsigned_abs()) * stride + x * scale + r.origin[0].unsigned_abs();
                let (mut rb, mut g) = (0u32, 0u32);
                for dy in 0..scale {
                    let i = (base + dy * stride) as usize;
                    for &p in &self.buffer[i..i + scale as usize] {
                        rb += p & 0xff00ff;
                        g += p & 0xff00
                    }
                }
                let n = scale * scale;
                rgba.extend([((rb / n) >> 16) as u8, ((g / n) >> 8) as u8, (rb / n) as u8, 255]);
            }
        }
        rgba
    }
}
