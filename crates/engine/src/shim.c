/*
 * Glue between QuickJS and Rust, plus native versions of the hot helpers in
 * upstream lib/kit.js. Noise and cell writes dominate frame time, so doing them
 * here makes recording a loop several times faster than interpreting them.
 * `cargo run -p xtask -- verify` compares the output with upstream frames.
 */
#include "../quickjs/quickjs.h"
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef const char *(*FindModule)(void *ud, const char *name, size_t *len);

typedef struct {
    int cols, rows;
    uint32_t *ch, *co; /* one code point and one colour key per cell */
    float *z;
} Grid;

typedef struct {
    JSRuntime *rt;
    JSContext *ctx;
    FindModule find;
    void *ud;
    JSValue meta, draw, palette;
    char err[512];
} Engine;

static JSClassID grid_class;

/* ---- noise: must match upstream hash2/noise2/fbm ---- */
static double hash2(double x, double y, double s) {
    uint32_t h = (uint32_t)(int64_t)(x * 374761393.0 + y * 668265263.0 + s * 2147483647.0);
    h = (h ^ (h >> 13)) * 1274126177u;
    return (double)(h ^ (h >> 16)) / 4294967296.0;
}
static double mixd(double a, double b, double t) { return a + (b - a) * t; }
static double noise2(double x, double y, double s) {
    double xi = floor(x), yi = floor(y), u = x - xi, v = y - yi;
    double xf = u * u * (3 - 2 * u), yf = v * v * (3 - 2 * v);
    return mixd(mixd(hash2(xi, yi, s), hash2(xi + 1, yi, s), xf),
                mixd(hash2(xi, yi + 1, s), hash2(xi + 1, yi + 1, s), xf), yf);
}
static double arg(JSContext *c, int argc, JSValueConst *argv, int i, double def) {
    double d = def;
    if (i < argc && !JS_IsUndefined(argv[i])) JS_ToFloat64(c, &d, argv[i]);
    return d;
}
static JSValue js_noise2(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    return JS_NewFloat64(c, noise2(arg(c, argc, argv, 0, NAN), arg(c, argc, argv, 1, NAN), arg(c, argc, argv, 2, 0)));
}
static JSValue js_fbm(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    double x = arg(c, argc, argv, 0, NAN), y = arg(c, argc, argv, 1, NAN);
    double oct = arg(c, argc, argv, 2, 4), seed = arg(c, argc, argv, 3, 0);
    double v = 0, amp = 0.5, f = 1, norm = 0;
    for (int i = 0; i < oct; i++) {
        v += amp * noise2(x * f, y * f, seed + i * 17);
        norm += amp; amp *= 0.5; f *= 2;
    }
    return JS_NewFloat64(c, v / norm);
}
static JSValue js_clamp(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    double v = arg(c, argc, argv, 0, NAN), a = arg(c, argc, argv, 1, 0), b = arg(c, argc, argv, 2, 1);
    return JS_NewFloat64(c, v < a ? a : v > b ? b : v);
}

/* ---- text decoding ---- */
static const char *utf8_next(const char *p, uint32_t *out) {
    const unsigned char *s = (const unsigned char *)p;
    if (s[0] < 0x80) { *out = s[0]; return p + 1; }
    if ((s[0] & 0xE0) == 0xC0 && s[1]) { *out = (s[0] & 31u) << 6 | (s[1] & 63u); return p + 2; }
    if ((s[0] & 0xF0) == 0xE0 && s[1] && s[2]) {
        *out = (s[0] & 15u) << 12 | (s[1] & 63u) << 6 | (s[2] & 63u);
        return p + 3;
    }
    if (s[1] && s[2] && s[3]) {
        *out = (s[0] & 7u) << 18 | (s[1] & 63u) << 12 | (s[2] & 63u) << 6 | (s[3] & 63u);
        return p + 4;
    }
    *out = 32;
    return p + 1;
}
static int utf8_put(uint32_t p, char *b) {
    if (p < 0x80) { b[0] = (char)p; return 1; }
    if (p < 0x800) { b[0] = (char)(0xC0 | p >> 6); b[1] = (char)(0x80 | (p & 63)); return 2; }
    if (p < 0x10000) {
        b[0] = (char)(0xE0 | p >> 12); b[1] = (char)(0x80 | (p >> 6 & 63)); b[2] = (char)(0x80 | (p & 63));
        return 3;
    }
    b[0] = (char)(0xF0 | p >> 18); b[1] = (char)(0x80 | (p >> 12 & 63));
    b[2] = (char)(0x80 | (p >> 6 & 63)); b[3] = (char)(0x80 | (p & 63));
    return 4;
}
/* First code point of a JS string. Missing values become a space. */
static uint32_t cell_char(JSContext *c, JSValueConst v) {
    uint32_t out = 32;
    if (JS_IsUndefined(v) || JS_IsNull(v)) return out;
    const char *s = JS_ToCString(c, v);
    if (s) { if (*s) utf8_next(s, &out); JS_FreeCString(c, s); }
    return out;
}

/* ---- Grid ---- */
static void grid_free(JSRuntime *rt, JSValueConst v) {
    Grid *g = JS_GetOpaque(v, grid_class);
    if (g) { free(g->ch); free(g->co); free(g->z); free(g); }
}
static JSClassDef grid_def = { "NativeGrid", .finalizer = grid_free };
static Grid *grid_of(JSContext *c, JSValueConst v) { return JS_GetOpaque2(c, v, grid_class); }

static JSValue grid_new(JSContext *c, JSValueConst target, int argc, JSValueConst *argv) {
    int32_t w = 0, h = 0;
    JS_ToInt32(c, &w, argv[0]);
    JS_ToInt32(c, &h, argv[1]);
    if (w < 1 || h < 1 || w > 4096 || h > 4096) return JS_ThrowRangeError(c, "bad grid size");
    JSValue proto = JS_GetPropertyStr(c, target, "prototype");
    JSValue o = JS_NewObjectProtoClass(c, proto, grid_class);
    JS_FreeValue(c, proto);
    if (JS_IsException(o)) return o;
    size_t n = (size_t)w * (size_t)h;
    Grid *g = calloc(1, sizeof *g);
    g->cols = w; g->rows = h;
    g->ch = malloc(n * 4); g->co = malloc(n * 4); g->z = calloc(n, 4);
    for (size_t i = 0; i < n; i++) g->ch[i] = g->co[i] = 32;
    JS_SetOpaque(o, g);
    JS_SetPropertyStr(c, o, "cols", JS_NewInt32(c, w));
    JS_SetPropertyStr(c, o, "rows", JS_NewInt32(c, h));
    return o;
}
static JSValue grid_clear(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    Grid *g = grid_of(c, self);
    if (!g) return JS_EXCEPTION;
    uint32_t ch = argc > 0 ? cell_char(c, argv[0]) : 32, co = argc > 1 ? cell_char(c, argv[1]) : 32;
    for (int i = 0, n = g->cols * g->rows; i < n; i++) { g->ch[i] = ch; g->co[i] = co; g->z[i] = -INFINITY; }
    return JS_DupValue(c, self);
}
static int grid_index(Grid *g, double x, double y) {
    x = floor(x); y = floor(y);
    if (!(x >= 0 && y >= 0 && x < g->cols && y < g->rows)) return -1;
    return (int)x + (int)y * g->cols;
}
static JSValue grid_set(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    Grid *g = grid_of(c, self);
    if (!g) return JS_EXCEPTION;
    int i = grid_index(g, arg(c, argc, argv, 0, NAN), arg(c, argc, argv, 1, NAN));
    if (i < 0) return JS_UNDEFINED;
    g->ch[i] = argc > 2 ? cell_char(c, argv[2]) : 32;
    if (argc > 3 && !JS_IsUndefined(argv[3])) g->co[i] = cell_char(c, argv[3]);
    return JS_UNDEFINED;
}
static JSValue grid_setz(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    Grid *g = grid_of(c, self);
    if (!g) return JS_EXCEPTION;
    int i = grid_index(g, arg(c, argc, argv, 0, NAN), arg(c, argc, argv, 1, NAN));
    if (i < 0) return JS_UNDEFINED;
    double z = arg(c, argc, argv, 2, NAN);
    if (z <= g->z[i]) return JS_UNDEFINED;
    g->z[i] = (float)z;
    g->ch[i] = argc > 3 ? cell_char(c, argv[3]) : 32;
    if (argc > 4 && !JS_IsUndefined(argv[4])) g->co[i] = cell_char(c, argv[4]);
    return JS_UNDEFINED;
}
static JSValue grid_get(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    Grid *g = grid_of(c, self);
    if (!g) return JS_EXCEPTION;
    int i = grid_index(g, arg(c, argc, argv, 0, NAN), arg(c, argc, argv, 1, NAN));
    char b[4];
    return JS_NewStringLen(c, b, (size_t)utf8_put(i < 0 ? 32 : g->ch[i], b));
}
static JSValue grid_text(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) {
    Grid *g = grid_of(c, self);
    if (!g) return JS_EXCEPTION;
    if (argc < 3) return JS_ThrowTypeError(c, "text(x, y, s) needs three arguments");
    double x = arg(c, argc, argv, 0, NAN), y = arg(c, argc, argv, 1, NAN);
    int colored = argc > 3 && !JS_IsUndefined(argv[3]);
    uint32_t co = colored ? cell_char(c, argv[3]) : 32, ch;
    const char *s = JS_ToCString(c, argv[2]);
    if (!s) return JS_EXCEPTION;
    int k = 0;
    for (const char *p = s; *p; k++) {
        p = utf8_next(p, &ch);
        int i = grid_index(g, x + k, y);
        if (i >= 0) { g->ch[i] = ch; if (colored) g->co[i] = co; }
        if (ch > 0xFFFF) k++; /* JS strings count UTF-16 units */
    }
    JS_FreeCString(c, s);
    return JS_UNDEFINED;
}
static JSValue grid_frame(JSContext *c, JSValueConst self, int argc, JSValueConst *argv) { return JS_DupValue(c, self); }

static const JSCFunctionListEntry grid_methods[] = {
    JS_CFUNC_DEF("clear", 2, grid_clear), JS_CFUNC_DEF("set", 4, grid_set),   JS_CFUNC_DEF("setZ", 5, grid_setz),
    JS_CFUNC_DEF("get", 2, grid_get),     JS_CFUNC_DEF("text", 4, grid_text), JS_CFUNC_DEF("frame", 0, grid_frame),
};

/* ---- engine ---- */
static JSModuleDef *load_module(JSContext *c, const char *name, void *ud) {
    Engine *e = ud;
    size_t len = 0;
    const char *src = e->find(e->ud, name, &len); /* src[len] is NUL */
    if (!src) { JS_ThrowReferenceError(c, "no module %s", name); return NULL; }
    JSValue v = JS_Eval(c, src, len, name, JS_EVAL_TYPE_MODULE | JS_EVAL_FLAG_COMPILE_ONLY);
    if (JS_IsException(v)) return NULL;
    JSModuleDef *m = JS_VALUE_GET_PTR(v);
    JS_FreeValue(c, v);
    return m;
}
static void take_error(Engine *e) {
    JSValue x = JS_GetException(e->ctx);
    const char *s = JS_ToCString(e->ctx, x);
    strncpy(e->err, s ? s : "unknown error", sizeof e->err - 1);
    if (s) JS_FreeCString(e->ctx, s);
    JS_FreeValue(e->ctx, x);
}
const char *aw_error(Engine *e) { return e->err; }

Engine *aw_new(FindModule find, void *ud) {
    Engine *e = calloc(1, sizeof *e);
    e->find = find; e->ud = ud;
    e->rt = JS_NewRuntime();
    JS_SetMemoryLimit(e->rt, (size_t)256 << 20);
    JS_SetMaxStackSize(e->rt, 512 << 10);
    JS_SetModuleLoaderFunc(e->rt, NULL, load_module, e);
    JSContext *c = e->ctx = JS_NewContext(e->rt);
    e->meta = e->draw = e->palette = JS_UNDEFINED;
    JS_NewClassID(e->rt, &grid_class);
    JS_NewClass(e->rt, grid_class, &grid_def);
    JSValue g = JS_GetGlobalObject(c), n = JS_NewObject(c), proto = JS_NewObject(c);
    JS_SetPropertyFunctionList(c, proto, grid_methods, sizeof grid_methods / sizeof *grid_methods);
    JSValue ctor = JS_NewCFunction2(c, grid_new, "NativeGrid", 2, JS_CFUNC_constructor, 0);
    JS_SetConstructor(c, ctor, proto);
    JS_FreeValue(c, proto);
    JS_SetPropertyStr(c, n, "NativeGrid", ctor);
    JS_SetPropertyStr(c, n, "noise2", JS_NewCFunction(c, js_noise2, "noise2", 3));
    JS_SetPropertyStr(c, n, "fbm", JS_NewCFunction(c, js_fbm, "fbm", 4));
    JS_SetPropertyStr(c, n, "clamp", JS_NewCFunction(c, js_clamp, "clamp", 3));
    JS_SetPropertyStr(c, g, "native", n);
    JS_FreeValue(c, g);
    return e;
}
void aw_free(Engine *e) {
    JS_FreeValue(e->ctx, e->meta);
    JS_FreeValue(e->ctx, e->draw);
    JS_FreeValue(e->ctx, e->palette);
    JS_FreeContext(e->ctx);
    JS_FreeRuntime(e->rt);
    free(e);
}

/* Import a piece. cols > 0 replaces the grid size it was written for. */
int aw_load(Engine *e, const char *slug, int cols, int rows) {
    JSContext *c = e->ctx, *x;
    char src[512];
    snprintf(src, sizeof src,
        "import make, { meta } from 'pieces/%s.js';"
        "if (%d > 0) { meta.cols = %d; meta.rows = %d; }"
        "globalThis.piece = { meta, draw: make() };", slug, cols, cols, rows);
    JSValue v = JS_Eval(c, src, strlen(src), "main.js", JS_EVAL_TYPE_MODULE);
    while (JS_ExecutePendingJob(e->rt, &x) > 0) {}
    if (JS_IsException(v)) { take_error(e); return 1; }
    if (JS_PromiseState(c, v) == JS_PROMISE_REJECTED) {
        JS_Throw(c, JS_PromiseResult(c, v));
        take_error(e);
        JS_FreeValue(c, v);
        return 1;
    }
    JS_FreeValue(c, v);
    JSValue g = JS_GetGlobalObject(c), p = JS_GetPropertyStr(c, g, "piece");
    e->meta = JS_GetPropertyStr(c, p, "meta");
    e->draw = JS_GetPropertyStr(c, p, "draw");
    e->palette = JS_GetPropertyStr(c, e->meta, "palette");
    JS_FreeValue(c, p);
    JS_FreeValue(c, g);
    return 0;
}
double aw_meta_num(Engine *e, const char *key) {
    double d = 0;
    JSValue v = JS_GetPropertyStr(e->ctx, e->meta, key);
    if (JS_IsNumber(v)) JS_ToFloat64(e->ctx, &d, v);
    JS_FreeValue(e->ctx, v);
    return d;
}
int aw_meta_str(Engine *e, const char *key, char *out, int cap) {
    JSValue v = JS_GetPropertyStr(e->ctx, e->meta, key);
    out[0] = 0;
    if (JS_IsString(v)) {
        const char *s = JS_ToCString(e->ctx, v);
        strncpy(out, s, (size_t)cap - 1);
        out[cap - 1] = 0;
        JS_FreeCString(e->ctx, s);
    }
    JS_FreeValue(e->ctx, v);
    return (int)strlen(out);
}
/* Palette as pairs of colour key and 0xRRGGBB. Returns the number of entries. */
int aw_palette(Engine *e, uint32_t *keys, uint32_t *rgb, int cap) {
    JSContext *c = e->ctx;
    JSPropertyEnum *tab;
    uint32_t n;
    int k = 0;
    if (!JS_IsObject(e->palette)) return 0;
    if (JS_GetOwnPropertyNames(c, &tab, &n, e->palette, JS_GPN_STRING_MASK | JS_GPN_ENUM_ONLY)) return 0;
    for (uint32_t i = 0; i < n; i++) {
        const char *key = JS_AtomToCString(c, tab[i].atom);
        JSValue v = JS_GetProperty(c, e->palette, tab[i].atom);
        const char *s = JS_ToCString(c, v);
        if (k < cap && key && s && s[0] == '#') {
            uint32_t p = (uint32_t)strtoul(s + 1, NULL, 16);
            if (strlen(s) == 4) p = (p >> 8 & 15) * 0x110000 | (p >> 4 & 15) * 0x1100 | (p & 15) * 0x11;
            utf8_next(key, &keys[k]);
            rgb[k++] = p;
        }
        if (key) JS_FreeCString(c, key);
        if (s) JS_FreeCString(c, s);
        JS_FreeValue(c, v);
    }
    JS_FreePropertyEnum(c, tab, n);
    return k;
}
/* Split newline-joined rows into cells. Short rows are padded with spaces. */
static void split_rows(const char *s, uint32_t *out, int cols, int rows) {
    uint32_t ch;
    int x = 0, y = 0;
    for (int i = 0; i < cols * rows; i++) out[i] = 32;
    while (*s && y < rows) {
        s = utf8_next(s, &ch);
        if (ch == 10) { y++; x = 0; continue; }
        if (x < cols) out[y * cols + x] = ch;
        x++;
    }
}
static void read_rows(JSContext *c, JSValueConst v, uint32_t *out, int cols, int rows) {
    const char *s = JS_IsString(v) ? JS_ToCString(c, v) : NULL;
    split_rows(s ? s : "", out, cols, rows);
    if (s) JS_FreeCString(c, s);
}
/* Draw time t into ch and co, both cols*rows long. Returns 0 on success. */
int aw_frame(Engine *e, double t, uint32_t *ch, uint32_t *co, int cols, int rows) {
    JSContext *c = e->ctx;
    JSValue a = JS_NewFloat64(c, t), f = JS_Call(c, e->draw, JS_UNDEFINED, 1, (JSValueConst *)&a);
    if (JS_IsException(f)) { take_error(e); return 1; }
    Grid *g = JS_IsObject(f) ? JS_GetOpaque(f, grid_class) : NULL;
    if (g) {
        for (int y = 0; y < rows; y++) for (int x = 0; x < cols; x++) {
            int in = x < g->cols && y < g->rows, i = y * g->cols + x;
            ch[y * cols + x] = in ? g->ch[i] : 32;
            co[y * cols + x] = in ? g->co[i] : 32;
        }
    } else if (JS_IsString(f)) {
        read_rows(c, f, ch, cols, rows);
        split_rows("", co, cols, rows);
    } else {
        JSValue text = JS_GetPropertyStr(c, f, "text"), color = JS_GetPropertyStr(c, f, "color");
        read_rows(c, text, ch, cols, rows);
        read_rows(c, color, co, cols, rows);
        JS_FreeValue(c, text); JS_FreeValue(c, color);
    }
    JS_FreeValue(c, f);
    return 0;
}
