//! Runs upstream art pieces in QuickJS and records them as reels.
mod js;
mod record;

pub use record::{SCENES, Want, record, still};

use common::pack;
use js::Engine;
use std::{collections::HashMap, ffi::CStr, ops::Range};

/// The modules of the art library: `pieces/<slug>.js` and the `lib/` files they import.
pub struct Library {
    bytes: Vec<u8>,
    files: HashMap<String, Range<usize>>,
}

impl Library {
    pub fn new(files: impl IntoIterator<Item = (String, Vec<u8>)>) -> Library {
        let mut l = Library { bytes: Vec::new(), files: HashMap::new() };
        for (name, data) in files {
            for part in [name.as_bytes(), &data] {
                l.bytes.extend((part.len() as u32).to_le_bytes());
                l.bytes.extend(part);
            }
            l.bytes.push(0); // QuickJS wants a NUL after the source
        }
        l.index();
        l
    }

    fn index(&mut self) {
        let mut at = 0;
        while at < self.bytes.len() {
            let mut part = || {
                let n = u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap()) as usize;
                at += 4 + n;
                at - n..at
            };
            let (name, data) = (part(), part());
            at += 1;
            self.files.insert(String::from_utf8_lossy(&self.bytes[name]).into_owned(), data);
        }
    }

    /// The source of a module.
    fn source(&self, name: &str) -> Option<&CStr> {
        let r = self.files.get(name)?;
        CStr::from_bytes_with_nul(self.bytes.get(r.start..=r.end)?).ok()
    }

    pub fn pieces(&self) -> Vec<String> {
        let slug = |n: &String| Some(n.strip_prefix("pieces/")?.strip_suffix(".js")?.to_string());
        let mut v: Vec<_> = self.files.keys().filter_map(slug).collect();
        v.sort();
        v
    }

    pub fn pack(&self) -> Vec<u8> {
        pack::pack(&self.bytes)
    }

    pub fn unpack(packed: &[u8]) -> Option<Library> {
        let mut l = Library { bytes: pack::unpack(packed)?, files: HashMap::new() };
        l.index();
        Some(l)
    }
}

/// One piece, loaded and ready to draw.
pub struct Piece<'a> {
    js: Engine<'a>,
    pub cols: usize,
    pub rows: usize,
    pub fps: u32,
    /// Code point and colour key of every cell in the last frame drawn.
    pub ch: Vec<u32>,
    pub co: Vec<u32>,
}

impl<'a> Piece<'a> {
    /// `size` replaces the grid the piece was written for.
    pub fn load(lib: &'a Library, slug: &str, size: Option<(usize, usize)>) -> Result<Piece<'a>, String> {
        if !common::config::is_slug(slug) {
            return Err(format!("bad piece name {slug:?}"));
        }
        let js = Engine::load(lib, slug, size)?;
        let [cols, rows, fps] = [c"cols", c"rows", c"fps"].map(|k| js.num(k) as usize);
        if !(1..=4096).contains(&cols) || !(1..=4096).contains(&rows) || fps == 0 {
            return Err("the piece has no size or frame rate".into());
        }
        let blank = vec![32; cols * rows];
        Ok(Piece { js, cols, rows, fps: fps as u32, ch: blank.clone(), co: blank })
    }

    pub fn text(&self, key: &CStr) -> String {
        self.js.text(key)
    }

    /// Pictures: square cells drawn as halftone dots.
    pub fn is_picture(&self) -> bool {
        self.text(c"cell") == "square"
    }

    pub fn palette(&self) -> HashMap<u32, u32> {
        self.js.palette()
    }

    pub fn draw(&mut self, t: f64) -> Result<(), String> {
        self.js.draw(t, self.cols, &mut self.ch, &mut self.co)
    }
}
