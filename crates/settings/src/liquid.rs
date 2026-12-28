//! Liquid Segments, Liquid Switch and Liquid Slider from devl.dev, ported from React to Rune.
//! Source: github.com/sean-brydon/devl.dev, src/registry/items (MIT, see licenses/devl.txt).
//!
//! Sizes and springs are the originals. The goo is not: devl blurs the shapes and thresholds the
//! result, which needs a GPU filter. Here a trailing blob and a thin neck follow the leading
//! blob on slower springs, which draws the same stretch and pinch as plain rounded boxes.
//! The colours, glass panels and metal button follow yusatweaks.com.
use rune::{Color, El, Phase, Spring, TextStyle, Tx, col, el, row, text};

/// Colours after yusatweaks.com: near black, white in three strengths, and one bright colour. Pink here, where that site is green.
#[derive(Clone, Copy)]
pub struct Theme {
    pub fg: Color,
    pub muted: Color,
    pub faint: Color,
    pub tint: Color,
    /// Fill behind groups of controls, and for hovered rows.
    pub soft: Color,
    pub line: Color,
    pub track: Color,
    /// Top and bottom of bright controls, and the ink on them.
    pub primary: [Color; 2],
    pub on_primary: Color,
    /// Top and bottom of glass cards and of metal buttons.
    pub glass: [Color; 2],
    pub metal: [Color; 2],
}

pub fn theme() -> Theme {
    let c = Color::srgb;
    let white = |a: f32| c(0xffffff).alpha(a);
    let pink = |a: f32| c(0xff73bb).alpha(a);
    Theme {
        fg: c(0xf5f7fc),
        muted: white(0.7),
        faint: white(0.5),
        tint: c(0xffb8dc),
        soft: pink(0.08),
        line: pink(0.17),
        track: white(0.12),
        primary: [c(0xff8ccb), c(0xf0318f)],
        on_primary: c(0x1c0010),
        glass: [c(0x1c0c15).alpha(0.94), c(0x0b0307).alpha(0.94)],
        metal: [c(0x2a2327), c(0x130f11)],
    }
}

pub const LABEL: TextStyle = TextStyle::new(14.0, 500.0);
pub const SMALL: TextStyle = TextStyle::new(12.0, 500.0);
pub const MONO: TextStyle = TextStyle::new(11.0, 400.0).mono();
pub const ROUND: f32 = 99.0;

/// A Motion spring (stiffness, damping, mass) as a Rune one.
fn spring(stiffness: f32, damping: f32, mass: f32) -> Spring {
    let period = std::f32::consts::TAU * (mass / stiffness).sqrt();
    let ratio = damping / (2.0 * (stiffness * mass).sqrt());
    Spring::from_response(period, ratio.min(1.0))
}

/// One option out of a few. The pill flows to the chosen one.
pub fn segments<S: 'static>(
    key: &'static str,
    label: &'static str,
    options: &[String],
    selected: usize,
    t: Theme,
    choose: impl Fn(&mut S, usize) + Clone + 'static,
) -> El {
    // Labels are centred, so a width close to the text's own is enough.
    let widths: Vec<f32> = options.iter().map(|o| 28.0 + 7.4 * o.chars().count() as f32).collect();
    let x = 4.0 + widths[..selected].iter().sum::<f32>();
    let w = widths[selected];
    let blob = |name: &'static str, left: f32, width: f32, inset: f32, s: Spring| {
        let height = 32.0 - inset * 2.0;
        el().key(name)
            .size(width, height)
            .radius(ROUND)
            .gradient(t.primary[0], t.primary[1])
            .absolute(left, 4.0 + inset)
            .motion(s)
    };
    let mut track = row()
        .key(key)
        .role("radiogroup")
        .label(label)
        .h(40.0)
        .px(4.0)
        .center_y()
        .radius(ROUND)
        .fill(t.soft)
        .child(blob("trail", x + w * 0.1, w * 0.8, 1.0, spring(230.0, 24.0, 1.0)))
        .child(blob("neck", x + w * 0.2, w * 0.6, 7.0, spring(340.0, 28.0, 0.9)))
        .child(blob("lead", x, w, 0.0, spring(520.0, 34.0, 0.8)));
    let count = options.len();
    for (i, option) in options.iter().enumerate() {
        let (press, step) = (choose.clone(), choose.clone());
        let on = i == selected;
        let ink = if on { t.on_primary } else { t.muted };
        track = track.child(
            row()
                .key(format!("option-{i}"))
                .role("radio")
                .label(option.clone())
                .checked(on)
                .focusable(true)
                .focus_ring(2.0, 2.0, t.tint)
                .size(widths[i], 32.0)
                .center()
                .radius(ROUND)
                .hover(if on { Color::TRANSPARENT } else { t.soft })
                .on_press(move |s: &mut S| press(s, i))
                .on_key(move |s: &mut S, k: &rune::KeyEvent, _: &mut Tx| {
                    let to = match k.key {
                        rune::Key::Right | rune::Key::Down => (i + 1) % count,
                        rune::Key::Left | rune::Key::Up => (i + count - 1) % count,
                        _ => return false,
                    };
                    step(s, to);
                    true
                })
                .child(text(option.clone()).font(LABEL).color(ink)),
        );
    }
    track
}

/// On or off. Two smaller drops lag behind the thumb.
pub fn switch<S: 'static>(
    key: &'static str,
    label: &'static str,
    on: bool,
    t: Theme,
    toggle: impl Fn(&mut S) + 'static,
) -> El {
    const THUMB: f32 = 20.0;
    let x = if on { 3.0 + 44.0 - 26.0 } else { 3.0 };
    let ink = if on { t.on_primary } else { Color::srgb(0xffffff) };
    let drop = |name: &'static str, share: f32, s: Spring| {
        let (d, inset) = (THUMB * share, THUMB * (1.0 - share) / 2.0);
        el().key(name).size(d, d).radius(ROUND).fill(ink).absolute(x + inset, 3.0 + inset).motion(s)
    };
    el().key(key)
        .role("switch")
        .label(label)
        .checked(on)
        .focusable(true)
        .focus_ring(2.0, 2.0, t.tint)
        .size(44.0, 26.0)
        .radius(ROUND)
        .fill(if on { t.primary[1] } else { t.track })
        .on_press(toggle)
        .child(drop("trail-b", 0.6, spring(170.0, 20.0, 1.0)))
        .child(drop("trail-a", 0.84, spring(300.0, 26.0, 1.0)))
        .child(drop("thumb", 1.0, spring(560.0, 34.0, 0.9)))
}

pub struct Range {
    pub min: u32,
    pub max: u32,
    pub step: u32,
    /// Length of the line, in points.
    pub width: f32,
}

/// A value on a line. While it is dragged, a bubble with the value rises
/// out of the thumb.
pub fn slider<S: 'static>(
    key: &'static str,
    label: &'static str,
    value: u32,
    range: Range,
    dragging: bool,
    t: Theme,
    set: impl Fn(&mut S, u32, bool) + Clone + 'static,
) -> El {
    const THUMB: f32 = 22.0;
    const HIT: f32 = 32.0;
    const RISE: f32 = 40.0;
    let Range { min, max, step, width } = range;
    let share = (value.clamp(min, max) - min) as f32 / (max - min) as f32;
    let x = THUMB / 2.0 + share * (width - THUMB);
    let round = |name: &'static str, w: f32, h: f32, cy: f32, s: Spring| {
        el().key(name)
            .size(w, h)
            .radius(ROUND)
            .gradient(t.primary[0], t.primary[1])
            .absolute(x - w / 2.0, cy - h / 2.0)
            .motion(s)
    };
    let (mid, up) = (HIT / 2.0, if dragging { RISE } else { 0.0 });
    let rise = spring(420.0, 24.0, 0.7);
    let (bw, bh) = if dragging { (36.0, 26.0) } else { (THUMB * 0.7, THUMB * 0.7) };
    let bubble = round("bubble", bw, bh, mid - up, rise)
        .center()
        .child(text(value.to_string()).font(SMALL).color(t.on_primary).opacity(if dragging { 1.0 } else { 0.0 }));
    let keyed = set.clone();
    el().key(key)
        .role("slider")
        .label(label)
        .a11y_value(value.to_string())
        .focusable(true)
        .focus_ring(2.0, 2.0, t.tint)
        .size(width, HIT)
        .radius(ROUND)
        .on_drag(move |s: &mut S, d, _| {
            let share = ((d.x - THUMB / 2.0) / (width - THUMB)).clamp(0.0, 1.0);
            let steps = (share * (max - min) as f32 / step as f32).round() as u32;
            set(s, (min + steps * step).min(max), d.phase != Phase::Up);
        })
        .on_key(move |s: &mut S, k: &rune::KeyEvent, _: &mut Tx| {
            let to = match k.key {
                rune::Key::Right | rune::Key::Up => (value + step).min(max),
                rune::Key::Left | rune::Key::Down => value.saturating_sub(step).max(min),
                _ => return false,
            };
            keyed(s, to, false);
            true
        })
        .child(el().size(width, 8.0).radius(ROUND).fill(t.track).absolute(0.0, mid - 4.0))
        .child(
            el().key("fill")
                .size(x, 8.0)
                .radius(ROUND)
                .gradient(t.primary[0], t.primary[1])
                .absolute(0.0, mid - 4.0)
                .motion(spring(900.0, 56.0, 0.6)),
        )
        .child(round("neck", 7.0, up.max(1.0), mid - up / 2.0, rise))
        .child(bubble)
        .child(round("trail", THUMB * 0.62, THUMB * 0.62, mid, spring(260.0, 26.0, 1.0)))
        .child(
            round("thumb", THUMB, THUMB, mid, spring(900.0, 56.0, 0.6))
                .center()
                .child(el().size(8.0, 8.0).radius(ROUND).fill(t.on_primary).opacity(if dragging { 0.0 } else { 0.9 })),
        )
}

/// A glass panel: lit from the top edge.
pub fn glass(radius: f32, t: Theme) -> El {
    col().radius(radius).gradient(t.glass[0], t.glass[1]).border_gradient(1.0, t.line, t.soft)
}

/// The main button: dark metal with a glowing key.
pub fn metal<S: 'static>(key: &'static str, label: &'static str, t: Theme, press: impl Fn(&mut S) + 'static) -> El {
    let arrow = row()
        .size(36.0, 36.0)
        .center()
        .radius(11.0)
        .gradient(t.primary[0], t.primary[1])
        .shadow(0.0, 18.0, t.primary[1].alpha(0.55))
        .child(text("\u{2197}").font(TextStyle::new(16.0, 600.0)).color(t.on_primary));
    pressable(key, label, t, press)
        .h(48.0)
        .pl(20.0)
        .pr(6.0)
        .gap(16.0)
        .radius(16.0)
        .gradient(t.metal[0], t.metal[1])
        .border_gradient(1.0, t.fg.alpha(0.5), t.fg.alpha(0.16))
        .child(text(label).font(TextStyle::new(15.0, 500.0).tracking(-0.4)).color(t.fg))
        .child(arrow)
}

/// Every other button.
pub fn button<S: 'static>(key: &'static str, label: &'static str, t: Theme, press: impl Fn(&mut S) + 'static) -> El {
    pressable(key, label, t, press)
        .h(48.0)
        .px(20.0)
        .radius(16.0)
        .fill(t.soft)
        .border(1.0, t.line)
        .child(text(label).font(TextStyle::new(15.0, 500.0).tracking(-0.4)).color(t.fg))
}

fn pressable<S: 'static>(key: &'static str, label: &'static str, t: Theme, press: impl Fn(&mut S) + 'static) -> El {
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .focus_ring(2.0, 2.0, t.tint)
        .center_y()
        .hover(t.soft)
        .press(t.line)
        .on_press(press)
}
