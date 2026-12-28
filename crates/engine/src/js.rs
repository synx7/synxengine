//! Runs one piece in QuickJS, a JavaScript engine in C that is the only part of this app not in
//! Rust. This file declares the few functions it needs from `quickjs/quickjs.h`.
//!
//! It also gives pieces native versions of the hot helpers in upstream `lib/kit.js`. Noise and
//! cell writes dominate the time of a frame, so doing them here makes recording several times
//! faster. `cargo run -p xtask -- verify` compares the output with upstream frames.
use crate::Library;
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::{null, null_mut},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

#[cfg(not(target_pointer_width = "64"))]
compile_error!("QuickJS packs its values differently on 32-bit targets");

/// `JSValue`. A copy does not count as a reference: `JS_FreeValue` must run once per owner.
#[repr(C)]
#[derive(Clone, Copy)]
struct Value {
    bits: u64,
    tag: i64,
}

const TAG_STRING: i64 = -7;
const TAG_STRING_ROPE: i64 = -6;
const TAG_OBJECT: i64 = -1;
const TAG_INT: i64 = 0;
const TAG_NULL: i64 = 2;
const TAG_UNDEFINED: i64 = 3;
const TAG_EXCEPTION: i64 = 6;
const TAG_FLOAT: i64 = 8;
const UNDEFINED: Value = Value { bits: 0, tag: TAG_UNDEFINED };
const EXCEPTION: Value = Value { bits: 0, tag: TAG_EXCEPTION };

const EVAL_MODULE: c_int = 1;
const EVAL_COMPILE_ONLY: c_int = 1 << 5;
const PROMISE_REJECTED: c_int = 2;
const NAMES_ENUMERABLE_STRINGS: c_int = 1 | 1 << 4;
const FUNCTION: c_int = 0;
const CONSTRUCTOR: c_int = 2;

type Context = *mut c_void;
type Runtime = *mut c_void;
type Native = unsafe extern "C" fn(Context, Value, c_int, *const Value) -> Value;

#[repr(C)]
struct ClassDef {
    name: *const c_char,
    finalizer: unsafe extern "C" fn(Runtime, Value),
    unused: [*const c_void; 3],
}

#[repr(C)]
struct Property {
    enumerable: bool,
    atom: u32,
}

#[allow(non_snake_case)]
unsafe extern "C" {
    fn JS_NewRuntime() -> Runtime;
    fn JS_FreeRuntime(rt: Runtime);
    fn JS_SetMemoryLimit(rt: Runtime, bytes: usize);
    fn JS_SetMaxStackSize(rt: Runtime, bytes: usize);
    fn JS_SetModuleLoaderFunc(
        rt: Runtime,
        normalize: *const c_void,
        load: unsafe extern "C" fn(Context, *const c_char, *mut c_void) -> *mut c_void,
        data: *mut c_void,
    );
    fn JS_ExecutePendingJob(rt: Runtime, ctx: *mut Context) -> c_int;
    fn JS_NewContext(rt: Runtime) -> Context;
    fn JS_FreeContext(ctx: Context);
    fn JS_NewClassID(rt: Runtime, id: *mut u32) -> u32;
    fn JS_NewClass(rt: Runtime, id: u32, def: *const ClassDef) -> c_int;
    fn JS_Eval(ctx: Context, src: *const c_char, len: usize, name: *const c_char, flags: c_int) -> Value;
    fn JS_Call(ctx: Context, f: Value, this: Value, argc: c_int, argv: *const Value) -> Value;
    fn JS_FreeValue(ctx: Context, v: Value);
    fn JS_DupValue(ctx: Context, v: Value) -> Value;
    fn JS_GetException(ctx: Context) -> Value;
    fn JS_Throw(ctx: Context, v: Value) -> Value;
    fn JS_ThrowTypeError(ctx: Context, format: *const c_char, ...) -> Value;
    fn JS_PromiseState(ctx: Context, v: Value) -> c_int;
    fn JS_PromiseResult(ctx: Context, v: Value) -> Value;
    fn JS_GetGlobalObject(ctx: Context) -> Value;
    fn JS_NewObject(ctx: Context) -> Value;
    fn JS_NewObjectProtoClass(ctx: Context, proto: Value, id: u32) -> Value;
    fn JS_NewCFunction2(
        ctx: Context,
        f: Native,
        name: *const c_char,
        args: c_int,
        kind: c_int,
        magic: c_int,
    ) -> Value;
    fn JS_SetConstructor(ctx: Context, f: Value, proto: Value) -> c_int;
    fn JS_GetPropertyStr(ctx: Context, v: Value, name: *const c_char) -> Value;
    fn JS_SetPropertyStr(ctx: Context, v: Value, name: *const c_char, to: Value) -> c_int;
    fn JS_GetProperty(ctx: Context, v: Value, atom: u32) -> Value;
    fn JS_GetOwnPropertyNames(
        ctx: Context,
        list: *mut *mut Property,
        len: *mut u32,
        v: Value,
        flags: c_int,
    ) -> c_int;
    fn JS_FreePropertyEnum(ctx: Context, list: *mut Property, len: u32);
    fn JS_AtomToValue(ctx: Context, atom: u32) -> Value;
    fn JS_SetOpaque(v: Value, data: *mut c_void) -> c_int;
    fn JS_GetOpaque(v: Value, id: u32) -> *mut c_void;
    fn JS_GetOpaque2(ctx: Context, v: Value, id: u32) -> *mut c_void;
    fn JS_ToFloat64(ctx: Context, to: *mut f64, v: Value) -> c_int;
    fn JS_ToCStringLen2(ctx: Context, len: *mut usize, v: Value, cesu8: bool) -> *const c_char;
    fn JS_FreeCString(ctx: Context, s: *const c_char);
    fn JS_NewStringLen(ctx: Context, s: *const c_char, len: usize) -> Value;
}

fn float(v: f64) -> Value {
    Value { bits: v.to_bits(), tag: TAG_FLOAT }
}

/// Lend the text of a value to `f`. Text that is not valid UTF-8 counts as empty.
unsafe fn with_text<R>(ctx: Context, v: Value, f: impl FnOnce(&str) -> R) -> R {
    unsafe {
        let mut len = 0;
        let s = JS_ToCStringLen2(ctx, &mut len, v, false);
        if s.is_null() {
            return f("");
        }
        let r = f(std::str::from_utf8(std::slice::from_raw_parts(s.cast(), len)).unwrap_or(""));
        JS_FreeCString(ctx, s);
        r
    }
}

/* ---- noise: must match upstream hash2, noise2 and fbm ---- */

fn hash2(x: f64, y: f64, s: f64) -> f64 {
    let h = (x * 374_761_393.0 + y * 668_265_263.0 + s * 2_147_483_647.0) as i64 as u32;
    let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    f64::from(h ^ (h >> 16)) / 4_294_967_296.0
}

fn noise2(x: f64, y: f64, s: f64) -> f64 {
    let (xi, yi) = (x.floor(), y.floor());
    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let (u, v) = (smooth(x - xi), smooth(y - yi));
    let top = mix(hash2(xi, yi, s), hash2(xi + 1.0, yi, s), u);
    mix(top, mix(hash2(xi, yi + 1.0, s), hash2(xi + 1.0, yi + 1.0, s), u), v)
}

fn fbm(x: f64, y: f64, octaves: f64, seed: f64) -> f64 {
    let (mut v, mut amp, mut f, mut norm, mut i) = (0.0, 0.5, 1.0, 0.0, 0.0);
    while i < octaves {
        v += amp * noise2(x * f, y * f, seed + i * 17.0);
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
        i += 1.0;
    }
    v / norm
}

/* ---- functions that pieces call ---- */

/// The arguments of a call.
struct Args {
    ctx: Context,
    count: usize,
    first: *const Value,
}

impl Args {
    /// An argument that was passed and is not `undefined`.
    fn get(&self, i: usize) -> Option<Value> {
        // SAFETY: QuickJS passes `count` values.
        (i < self.count).then(|| unsafe { *self.first.add(i) }).filter(|v| v.tag != TAG_UNDEFINED)
    }

    fn num(&self, i: usize, default: f64) -> f64 {
        match self.get(i) {
            None => default,
            Some(v) if v.tag == TAG_FLOAT => f64::from_bits(v.bits),
            Some(v) if v.tag == TAG_INT => f64::from(v.bits as i32),
            Some(v) => {
                let mut n = f64::NAN;
                unsafe { JS_ToFloat64(self.ctx, &mut n, v) };
                n
            }
        }
    }

    /// The first character of an argument. A missing one is a space.
    fn char(&self, i: usize) -> u32 {
        match self.get(i) {
            Some(v) if v.tag != TAG_NULL => {
                unsafe { with_text(self.ctx, v, |s| s.chars().next()) }.map_or(32, u32::from)
            }
            _ => 32,
        }
    }
}

unsafe extern "C" fn js_noise2(ctx: Context, _: Value, argc: c_int, argv: *const Value) -> Value {
    let a = Args { ctx, count: argc as usize, first: argv };
    float(noise2(a.num(0, f64::NAN), a.num(1, f64::NAN), a.num(2, 0.0)))
}

unsafe extern "C" fn js_fbm(ctx: Context, _: Value, argc: c_int, argv: *const Value) -> Value {
    let a = Args { ctx, count: argc as usize, first: argv };
    float(fbm(a.num(0, f64::NAN), a.num(1, f64::NAN), a.num(2, 4.0), a.num(3, 0.0)))
}

unsafe extern "C" fn js_clamp(ctx: Context, _: Value, argc: c_int, argv: *const Value) -> Value {
    let a = Args { ctx, count: argc as usize, first: argv };
    let (v, low, high) = (a.num(0, f64::NAN), a.num(1, 0.0), a.num(2, 1.0));
    float(if v < low { low } else if v > high { high } else { v })
}

/// Upstream `Grid`: a character and a colour key per cell, and a depth for `setZ`.
struct Grid {
    cols: usize,
    rows: usize,
    ch: Vec<u32>,
    co: Vec<u32>,
    z: Vec<f32>,
}

impl Grid {
    fn index(&self, x: f64, y: f64) -> Option<usize> {
        let (x, y) = (x.floor(), y.floor());
        let inside = x >= 0.0 && y >= 0.0 && x < self.cols as f64 && y < self.rows as f64;
        inside.then(|| x as usize + y as usize * self.cols)
    }
}

/// The class of `Grid` objects. Every runtime gives out the same first number.
static GRID: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn grid_free(_: Runtime, v: Value) {
    unsafe {
        let g = JS_GetOpaque(v, GRID.load(Relaxed)).cast::<Grid>();
        if !g.is_null() {
            drop(Box::from_raw(g));
        }
    }
}

/// Calls `f` with the grid behind `this`, or fails the call when it is something else.
unsafe fn on_grid(
    ctx: Context,
    this: Value,
    argc: c_int,
    argv: *const Value,
    f: impl FnOnce(&mut Grid, Args) -> Value,
) -> Value {
    unsafe {
        let g = JS_GetOpaque2(ctx, this, GRID.load(Relaxed)).cast::<Grid>();
        // SAFETY: only `grid_new` sets this pointer, and no call into a grid starts another.
        if g.is_null() { EXCEPTION } else { f(&mut *g, Args { ctx, count: argc as usize, first: argv }) }
    }
}

unsafe extern "C" fn grid_new(ctx: Context, target: Value, argc: c_int, argv: *const Value) -> Value {
    unsafe {
        let a = Args { ctx, count: argc as usize, first: argv };
        let (w, h) = (a.num(0, 0.0), a.num(1, 0.0));
        if !((1.0..=4096.0).contains(&w) && (1.0..=4096.0).contains(&h)) {
            return JS_ThrowTypeError(ctx, c"bad grid size".as_ptr());
        }
        let (cols, rows) = (w as usize, h as usize);
        let proto = JS_GetPropertyStr(ctx, target, c"prototype".as_ptr());
        let o = JS_NewObjectProtoClass(ctx, proto, GRID.load(Relaxed));
        JS_FreeValue(ctx, proto);
        if o.tag == TAG_EXCEPTION {
            return o;
        }
        let n = cols * rows;
        let g = Grid { cols, rows, ch: vec![32; n], co: vec![32; n], z: vec![0.0; n] };
        JS_SetOpaque(o, Box::into_raw(Box::new(g)).cast());
        JS_SetPropertyStr(ctx, o, c"cols".as_ptr(), float(cols as f64));
        JS_SetPropertyStr(ctx, o, c"rows".as_ptr(), float(rows as f64));
        o
    }
}

unsafe extern "C" fn grid_clear(ctx: Context, this: Value, argc: c_int, argv: *const Value) -> Value {
    unsafe {
        on_grid(ctx, this, argc, argv, |g, a| {
            g.ch.fill(a.char(0));
            g.co.fill(a.char(1));
            g.z.fill(f32::NEG_INFINITY);
            JS_DupValue(ctx, this)
        })
    }
}

unsafe extern "C" fn grid_set(ctx: Context, this: Value, argc: c_int, argv: *const Value) -> Value {
    unsafe {
        on_grid(ctx, this, argc, argv, |g, a| {
            if let Some(i) = g.index(a.num(0, f64::NAN), a.num(1, f64::NAN)) {
                g.ch[i] = a.char(2);
                if a.get(3).is_some() {
                    g.co[i] = a.char(3);
                }
            }
            UNDEFINED
        })
    }
}

unsafe extern "C" fn grid_set_z(ctx: Context, this: Value, argc: c_int, argv: *const Value) -> Value {
    unsafe {
        on_grid(ctx, this, argc, argv, |g, a| {
            let z = a.num(2, f64::NAN);
            // Written so that a depth that is not a number passes, as it does upstream.
            if let Some(i) = g.index(a.num(0, f64::NAN), a.num(1, f64::NAN))
                && !(z <= f64::from(g.z[i]))
            {
                g.z[i] = z as f32;
                g.ch[i] = a.char(3);
                if a.get(4).is_some() {
                    g.co[i] = a.char(4);
                }
            }
            UNDEFINED
        })
    }
}

unsafe extern "C" fn grid_get(ctx: Context, this: Value, argc: c_int, argv: *const Value) -> Value {
    unsafe {
        on_grid(ctx, this, argc, argv, |g, a| {
            let c = g.index(a.num(0, f64::NAN), a.num(1, f64::NAN)).map_or(32, |i| g.ch[i]);
            let mut buf = [0; 4];
            let s = char::from_u32(c).unwrap_or(' ').encode_utf8(&mut buf);
            JS_NewStringLen(ctx, s.as_ptr().cast(), s.len())
        })
    }
}

unsafe extern "C" fn grid_text(ctx: Context, this: Value, argc: c_int, argv: *const Value) -> Value {
    unsafe {
        on_grid(ctx, this, argc, argv, |g, a| {
            let (mut x, y) = (a.num(0, f64::NAN), a.num(1, f64::NAN));
            let color = a.get(3).map(|_| a.char(3));
            with_text(ctx, a.get(2).unwrap_or(UNDEFINED), |s| {
                for c in s.chars() {
                    if let Some(i) = g.index(x, y) {
                        g.ch[i] = c.into();
                        g.co[i] = color.unwrap_or(g.co[i]);
                    }
                    x += c.len_utf16() as f64; // JavaScript counts these
                }
            });
            UNDEFINED
        })
    }
}

unsafe extern "C" fn grid_frame(ctx: Context, this: Value, _: c_int, _: *const Value) -> Value {
    unsafe { JS_DupValue(ctx, this) }
}

/* ---- the engine ---- */

unsafe extern "C" fn load_module(ctx: Context, name: *const c_char, lib: *mut c_void) -> *mut c_void {
    unsafe {
        // SAFETY: `Engine::load` passes the library, which outlives the engine.
        let lib = &*lib.cast::<Library>();
        let Some(src) = CStr::from_ptr(name).to_str().ok().and_then(|n| lib.source(n)) else {
            JS_ThrowTypeError(ctx, c"no module %s".as_ptr(), name);
            return null_mut();
        };
        let v = JS_Eval(ctx, src.as_ptr(), src.count_bytes(), name, EVAL_MODULE | EVAL_COMPILE_ONLY);
        if v.tag == TAG_EXCEPTION {
            return null_mut();
        }
        // The context keeps the module, so this reference is not needed.
        JS_FreeValue(ctx, v);
        v.bits as *mut c_void
    }
}

/// One piece in its own JavaScript runtime.
pub struct Engine<'a> {
    rt: Runtime,
    ctx: Context,
    meta: Value,
    draw: Value,
    _lib: &'a Library,
}

impl<'a> Engine<'a> {
    /// Import a piece and create its drawing function. `size` replaces the grid it is made for.
    pub fn load(lib: &'a Library, slug: &str, size: Option<(usize, usize)>) -> Result<Engine<'a>, String> {
        unsafe {
            let rt = JS_NewRuntime();
            JS_SetMemoryLimit(rt, 256 << 20);
            JS_SetMaxStackSize(rt, 512 << 10);
            JS_SetModuleLoaderFunc(rt, null(), load_module, std::ptr::from_ref(lib).cast_mut().cast());
            let mut e = Engine { rt, ctx: JS_NewContext(rt), meta: UNDEFINED, draw: UNDEFINED, _lib: lib };
            e.add_natives();
            let resize = size.map_or(String::new(), |(c, r)| format!("meta.cols = {c}; meta.rows = {r};"));
            let src = format!(
                "import make, {{ meta }} from 'pieces/{slug}.js'; {resize} globalThis.piece = {{ meta, draw: make() }};"
            );
            let src = CString::new(src).map_err(|e| e.to_string())?;
            let done = JS_Eval(e.ctx, src.as_ptr(), src.count_bytes(), c"main.js".as_ptr(), EVAL_MODULE);
            let mut other = null_mut();
            while JS_ExecutePendingJob(rt, &mut other) > 0 {}
            if done.tag == TAG_EXCEPTION {
                return Err(e.error());
            }
            let failed = JS_PromiseState(e.ctx, done) == PROMISE_REJECTED;
            if failed {
                JS_Throw(e.ctx, JS_PromiseResult(e.ctx, done));
            }
            JS_FreeValue(e.ctx, done);
            if failed {
                return Err(e.error());
            }
            let global = JS_GetGlobalObject(e.ctx);
            let piece = e.get(global, c"piece");
            (e.meta, e.draw) = (e.get(piece, c"meta"), e.get(piece, c"draw"));
            JS_FreeValue(e.ctx, piece);
            JS_FreeValue(e.ctx, global);
            Ok(e)
        }
    }

    unsafe fn add_natives(&self) {
        const METHODS: [(&CStr, Native); 6] = [
            (c"clear", grid_clear),
            (c"set", grid_set),
            (c"setZ", grid_set_z),
            (c"get", grid_get),
            (c"text", grid_text),
            (c"frame", grid_frame),
        ];
        const HELPERS: [(&CStr, Native); 3] = [(c"noise2", js_noise2), (c"fbm", js_fbm), (c"clamp", js_clamp)];
        unsafe {
            let ctx = self.ctx;
            let mut id = 0;
            JS_NewClassID(self.rt, &mut id);
            GRID.store(id, Relaxed);
            let def = ClassDef { name: c"NativeGrid".as_ptr(), finalizer: grid_free, unused: [null(); 3] };
            JS_NewClass(self.rt, id, &def);
            let add = |to: Value, (name, f): (&CStr, Native)| {
                let f = JS_NewCFunction2(ctx, f, name.as_ptr(), 0, FUNCTION, 0);
                JS_SetPropertyStr(ctx, to, name.as_ptr(), f);
            };
            let (native, proto) = (JS_NewObject(ctx), JS_NewObject(ctx));
            METHODS.into_iter().for_each(|m| add(proto, m));
            HELPERS.into_iter().for_each(|h| add(native, h));
            let grid = JS_NewCFunction2(ctx, grid_new, c"NativeGrid".as_ptr(), 2, CONSTRUCTOR, 0);
            JS_SetConstructor(ctx, grid, proto);
            JS_FreeValue(ctx, proto);
            JS_SetPropertyStr(ctx, native, c"NativeGrid".as_ptr(), grid);
            let global = JS_GetGlobalObject(ctx);
            JS_SetPropertyStr(ctx, global, c"native".as_ptr(), native);
            JS_FreeValue(ctx, global);
        }
    }

    unsafe fn get(&self, from: Value, key: &CStr) -> Value {
        unsafe { JS_GetPropertyStr(self.ctx, from, key.as_ptr()) }
    }

    fn error(&self) -> String {
        unsafe {
            let x = JS_GetException(self.ctx);
            let s = with_text(self.ctx, x, str::to_string);
            JS_FreeValue(self.ctx, x);
            s
        }
    }

    /// A number in the piece's `meta`, or 0.
    pub fn num(&self, key: &CStr) -> f64 {
        unsafe {
            let (v, mut n) = (self.get(self.meta, key), 0.0);
            if v.tag == TAG_INT || v.tag == TAG_FLOAT {
                JS_ToFloat64(self.ctx, &mut n, v);
            }
            JS_FreeValue(self.ctx, v);
            n
        }
    }

    /// A string in the piece's `meta`, or nothing.
    pub fn text(&self, key: &CStr) -> String {
        unsafe {
            let v = self.get(self.meta, key);
            let s = if is_text(v) { with_text(self.ctx, v, str::to_string) } else { String::new() };
            JS_FreeValue(self.ctx, v);
            s
        }
    }

    /// Colours by key, as 0xRRGGBB.
    pub fn palette(&self) -> HashMap<u32, u32> {
        let mut out = HashMap::new();
        unsafe {
            let ctx = self.ctx;
            let palette = self.get(self.meta, c"palette");
            let (mut list, mut len) = (null_mut(), 0);
            if palette.tag == TAG_OBJECT
                && JS_GetOwnPropertyNames(ctx, &mut list, &mut len, palette, NAMES_ENUMERABLE_STRINGS) == 0
            {
                for i in 0..len as usize {
                    let atom = (*list.add(i)).atom;
                    let (key, color) = (JS_AtomToValue(ctx, atom), JS_GetProperty(ctx, palette, atom));
                    let name = with_text(ctx, key, |s| s.chars().next());
                    if let (Some(k), Some(rgb)) = (name, with_text(ctx, color, hex)) {
                        out.insert(k.into(), rgb);
                    }
                    JS_FreeValue(ctx, key);
                    JS_FreeValue(ctx, color);
                }
                JS_FreePropertyEnum(ctx, list, len);
            }
            JS_FreeValue(ctx, palette);
        }
        out
    }

    /// Draw time `t` into `ch` and `co`, rows of `cols` cells.
    pub fn draw(&mut self, t: f64, cols: usize, ch: &mut [u32], co: &mut [u32]) -> Result<(), String> {
        unsafe {
            let frame = JS_Call(self.ctx, self.draw, UNDEFINED, 1, &float(t));
            if frame.tag == TAG_EXCEPTION {
                return Err(self.error());
            }
            ch.fill(32);
            co.fill(32);
            let grid = JS_GetOpaque(frame, GRID.load(Relaxed)).cast::<Grid>();
            if !grid.is_null() {
                let g = &*grid;
                let rows = ch.chunks_exact_mut(cols).zip(co.chunks_exact_mut(cols));
                for ((to_ch, to_co), (ch, co)) in rows.zip(g.ch.chunks(g.cols).zip(g.co.chunks(g.cols))) {
                    let n = cols.min(g.cols);
                    to_ch[..n].copy_from_slice(&ch[..n]);
                    to_co[..n].copy_from_slice(&co[..n]);
                }
            } else if is_text(frame) {
                with_text(self.ctx, frame, |s| split(s, cols, ch));
            } else {
                for (key, to) in [(c"text", ch), (c"color", co)] {
                    let v = self.get(frame, key);
                    if is_text(v) {
                        with_text(self.ctx, v, |s| split(s, cols, to));
                    }
                    JS_FreeValue(self.ctx, v);
                }
            }
            JS_FreeValue(self.ctx, frame);
        }
        Ok(())
    }
}

impl Drop for Engine<'_> {
    fn drop(&mut self) {
        unsafe {
            JS_FreeValue(self.ctx, self.meta);
            JS_FreeValue(self.ctx, self.draw);
            JS_FreeContext(self.ctx);
            JS_FreeRuntime(self.rt);
        }
    }
}

fn is_text(v: Value) -> bool {
    v.tag == TAG_STRING || v.tag == TAG_STRING_ROPE
}

/// Rows separated by line breaks, into cells.
fn split(s: &str, cols: usize, to: &mut [u32]) {
    for (line, row) in s.split('\n').zip(to.chunks_exact_mut(cols)) {
        line.chars().zip(row).for_each(|(c, cell)| *cell = c.into());
    }
}

/// `#rrggbb` or `#rgb`.
fn hex(s: &str) -> Option<u32> {
    let digits = s.strip_prefix('#')?;
    let v = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(v),
        3 => Some(((v >> 8) & 15) * 0x11_0000 | ((v >> 4) & 15) * 0x1100 | (v & 15) * 0x11),
        _ => None,
    }
}
