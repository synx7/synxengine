//! Runs upstream art pieces in QuickJS and records them as reels.
mod record;

pub use record::{SCENES, Want, record, still};

use common::pack;
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ops::Range,
    ptr::null,
};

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

#[repr(C)]
struct Raw(c_void);

unsafe extern "C" {
    fn aw_new(find: extern "C" fn(*mut c_void, *const c_char, *mut usize) -> *const u8, ud: *mut c_void) -> *mut Raw;
    fn aw_free(e: *mut Raw);
    fn aw_error(e: *mut Raw) -> *const c_char;
    fn aw_load(e: *mut Raw, slug: *const c_char, cols: c_int, rows: c_int) -> c_int;
    fn aw_meta_num(e: *mut Raw, key: *const c_char) -> f64;
    fn aw_meta_str(e: *mut Raw, key: *const c_char, out: *mut u8, cap: c_int) -> c_int;
    fn aw_palette(e: *mut Raw, keys: *mut u32, rgb: *mut u32, cap: c_int) -> c_int;
    fn aw_frame(e: *mut Raw, t: f64, ch: *mut u32, co: *mut u32, cols: c_int, rows: c_int) -> c_int;
}

extern "C" fn find(ud: *mut c_void, name: *const c_char, len: *mut usize) -> *const u8 {
    // SAFETY: `ud` is the library the engine borrows, and `name` is a C string from QuickJS.
    let (lib, name) = unsafe { (&*ud.cast::<Library>(), CStr::from_ptr(name)) };
    match name.to_str().ok().and_then(|n| lib.files.get(n)) {
        Some(r) => {
            unsafe { *len = r.len() };
            lib.bytes[r.clone()].as_ptr()
        }
        None => null(),
    }
}

/// One piece, loaded and ready to draw.
pub struct Piece<'a> {
    raw: *mut Raw,
    pub cols: usize,
    pub rows: usize,
    pub fps: u32,
    /// Code point and colour key of every cell in the last frame drawn.
    pub ch: Vec<u32>,
    pub co: Vec<u32>,
    _lib: &'a Library,
}

impl<'a> Piece<'a> {
    /// `size` replaces the grid the piece was written for.
    pub fn load(lib: &'a Library, slug: &str, size: Option<(usize, usize)>) -> Result<Piece<'a>, String> {
        if !common::config::is_slug(slug) {
            return Err(format!("bad piece name {slug:?}"));
        }
        let (c, r) = size.unwrap_or((0, 0));
        let name = CString::new(slug).unwrap();
        // SAFETY: the engine only reads the library, which outlives the piece.
        let raw = unsafe { aw_new(find, std::ptr::from_ref(lib).cast_mut().cast()) };
        let mut p = Piece { raw, cols: 0, rows: 0, fps: 0, ch: Vec::new(), co: Vec::new(), _lib: lib };
        if unsafe { aw_load(raw, name.as_ptr(), c as c_int, r as c_int) } != 0 {
            return Err(p.error());
        }
        (p.cols, p.rows, p.fps) = (p.num(c"cols") as usize, p.num(c"rows") as usize, p.num(c"fps") as u32);
        if p.cols == 0 || p.rows == 0 || p.fps == 0 {
            return Err("the piece has no size or frame rate".into());
        }
        p.ch = vec![32; p.cols * p.rows];
        p.co = p.ch.clone();
        Ok(p)
    }

    fn error(&self) -> String {
        unsafe { CStr::from_ptr(aw_error(self.raw)) }.to_string_lossy().into_owned()
    }

    fn num(&self, key: &CStr) -> f64 {
        unsafe { aw_meta_num(self.raw, key.as_ptr()) }
    }

    pub fn text(&self, key: &CStr) -> String {
        let mut b = vec![0u8; 1024];
        let n = unsafe { aw_meta_str(self.raw, key.as_ptr(), b.as_mut_ptr(), b.len() as c_int) };
        String::from_utf8_lossy(&b[..n as usize]).into_owned()
    }

    /// Pictures: square cells drawn as halftone dots.
    pub fn is_picture(&self) -> bool {
        self.text(c"cell") == "square"
    }

    pub fn palette(&self) -> HashMap<u32, u32> {
        let (mut keys, mut rgb) = ([0u32; 256], [0u32; 256]);
        let n = unsafe { aw_palette(self.raw, keys.as_mut_ptr(), rgb.as_mut_ptr(), 256) };
        keys.into_iter().zip(rgb).take(n as usize).collect()
    }

    pub fn draw(&mut self, t: f64) -> Result<(), String> {
        let (c, r) = (self.cols as c_int, self.rows as c_int);
        match unsafe { aw_frame(self.raw, t, self.ch.as_mut_ptr(), self.co.as_mut_ptr(), c, r) } {
            0 => Ok(()),
            _ => Err(self.error()),
        }
    }
}

impl Drop for Piece<'_> {
    fn drop(&mut self) {
        unsafe { aw_free(self.raw) }
    }
}
