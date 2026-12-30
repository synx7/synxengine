//! Colours and controls. The look follows synxclip and synxvoice: near-black, Archivo, large titles
//! and one bright action per page. The brand colour here is pink.
use super::State;
use rune::{Color, Drag, El, Family, Phase, TextStyle, Tx, WheelEvent, col, el, row, text};

/// The brand colour. It marks everything that is active, live or selected.
pub const PINK: u32 = 0xff6bb8;
/// The filled part of a slider, dark enough for the thumb to stand out.
pub const PLUM: u32 = 0x4d1a36;
pub const WHITE: u32 = 0xf8f2f5;
pub const GREY: u32 = 0x9d8e96;
pub const DIM: u32 = 0x695a62;
/// Off switches and other inactive controls.
pub const DUSK: u32 = 0x3a2d34;
/// Slider tracks and fields.
pub const PANEL: u32 = 0x180f14;
pub const LINE: u32 = 0x231920;
pub const INK: u32 = 0x14030b;
pub const BG: u32 = 0x080507;

pub fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}

pub fn font(size: f32) -> TextStyle {
    TextStyle::new(size, 400.).family(Family::Named("Archivo"))
}

pub fn txt(s: &str, size: f32, ink: u32) -> El {
    text(s.to_owned()).font(font(size)).color(c(ink))
}

pub fn title_font(size: f32) -> TextStyle {
    TextStyle::new(size, 500.).family(Family::Named("Archivo Expanded"))
}

pub fn display(s: &str, size: f32, ink: u32) -> El {
    text(s.to_owned()).font(title_font(size)).color(c(ink))
}

pub fn press(key: &str, label: &str, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    row()
        .key(key.to_owned())
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .focus_ring(2., 3., c(PINK))
        .center_y()
        .on_press(f)
}

/// Text that does something. `active` is the current page, or the more important of two links.
pub fn link(key: &str, s: &str, active: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    press(key, s, f).h(38.).child(txt(s, 14., if active { WHITE } else { GREY }))
}

/// One option out of a few, as plain text. The space after it is part of it, so a row can wrap.
pub fn option(key: &str, s: &str, chosen: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    press(key, s, f).role("radio").checked(chosen).h(34.).pr(22.).child(txt(s, 15., if chosen { PINK } else { GREY }))
}

/// One option on its own line, with a note.
pub fn radio(key: &str, s: &str, note: &str, chosen: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    let line = row().center_y().gap(12.).child(txt(s, 18., if chosen { WHITE } else { DIM })).child(txt(
        note,
        14.,
        if chosen { GREY } else { DIM },
    ));
    press(key, s, f).role("radio").checked(chosen).h(36.).child(line)
}

pub fn flag(on: bool) -> El {
    let (x, ink) = if on { (18., INK) } else { (2., GREY) };
    let thumb = el().size(16., 16.).radius(8.).absolute(x, 2.).fill(c(ink));
    el().size(36., 20.).radius(10.).fill(c(if on { PINK } else { DUSK })).child(thumb)
}

pub fn switch(key: &str, name: &str, on: bool, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    press(key, name, f).role("switch").checked(on).h(44.).gap(16.).child(flag(on)).child(txt(
        name,
        18.,
        if on { WHITE } else { GREY },
    ))
}

/// The one bright action on a page.
pub fn pill(key: &str, label: &str, width: f32, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    press(key, label, f)
        .size(width, 56.)
        .center()
        .radius(28.)
        .fill(c(PINK))
        .hover(Color::BLACK.alpha(0.1))
        .press_scale(0.97)
        .child(txt(label, 16., INK))
}

/// The same place on a page when there is nothing left to do.
pub fn done(label: &str, width: f32) -> El {
    row().size(width, 56.).center().radius(28.).fill(c(PLUM)).child(txt(label, 16., WHITE))
}

/// A small round marker for on and off.
pub fn dot(on: bool) -> El {
    el().size(6., 6.).radius(3.).fill(c(if on { PINK } else { DIM }))
}

pub fn section(title: &str, about: &str) -> El {
    let head = col().gap(4.).child(display(title, 22., WHITE));
    if about.is_empty() { head } else { head.child(txt(about, 14., GREY)) }
}

/// The box around a text field.
pub fn field(width: f32) -> El {
    row().size(width, 38.).px(14.).radius(10.).center_y().fill(c(PANEL))
}

/// A number the user can drag. Dragging only shows it. Letting go applies it.
#[derive(Clone, Copy)]
pub struct Value {
    pub name: &'static str,
    pub value: u32,
    pub min: u32,
    pub max: u32,
    pub step: u32,
    pub default: u32,
    pub unit: &'static str,
    /// Called with whether the slider is still held.
    pub set: fn(&mut State, u32, bool),
}

impl Value {
    fn share(self) -> f32 {
        (self.value.clamp(self.min, self.max) - self.min) as f32 / (self.max - self.min) as f32
    }

    fn at(self, share: f32) -> u32 {
        let steps = (share.clamp(0., 1.) * (self.max - self.min) as f32 / self.step as f32).round() as u32;
        (self.min + steps * self.step).min(self.max)
    }

    fn moved(self, steps: i32) -> u32 {
        self.value.saturating_add_signed(steps * self.step as i32).clamp(self.min, self.max)
    }

    /// Drag, scroll or use the arrow keys. Double-click for the default.
    fn track(self, w: f32, h: f32) -> El {
        el().key(self.name)
            .role("slider")
            .label(self.name)
            .range_value(self.value.into(), self.min.into(), self.max.into())
            .focusable(true)
            .focus_ring(2., 3., c(PINK))
            .size(w, h)
            .on_drag(move |s: &mut State, d: &mut Drag, _| {
                if d.cancelled() {
                    return (self.set)(s, d.data as u32, false);
                }
                match d.phase {
                    Phase::Down if d.clicks == 2 => return (self.set)(s, self.default, false),
                    Phase::Down => d.data = self.value as f32,
                    _ if d.clicks >= 2 && d.dx.abs() < 4. => return,
                    _ => {}
                }
                (self.set)(s, self.at(d.x / w), d.phase != Phase::Up)
            })
            .on_wheel(move |s: &mut State, e: WheelEvent, _| {
                if e.dy == 0. {
                    return false;
                }
                (self.set)(s, self.moved(e.dy.signum() as i32), false);
                true
            })
            .on_step(move |s: &mut State, steps, _| (self.set)(s, self.moved(steps), false))
    }

    /// Name and value over a bar.
    pub fn slim(self, w: f32) -> El {
        let at = self.share() * w;
        let block = |x: f32, y: f32, w: f32, h: f32, ink| el().absolute(x, y).size(w, h).radius(4.).fill(c(ink));
        let words = row().h(26.).center_y().justify_between().child(txt(self.name, 14., GREY)).child(txt(
            &format!("{}{}", self.value, self.unit),
            14.,
            WHITE,
        ));
        let bar = self
            .track(w, 28.)
            .child(block(0., 4., w, 20., PANEL))
            .child(block(0., 4., at, 20., PLUM))
            .child(block((at - 2.).clamp(0., w - 4.), 1., 4., 26., PINK));
        col().size(w, 60.).child(words).child(bar)
    }

    /// A main control: a large number over a ruled line.
    pub fn large(self, w: f32) -> El {
        let at = self.share() * w;
        let mut ruler = self.track(w, 40.);
        for i in 0..=12 {
            let (tall, ink) = match i {
                0 | 6 | 12 => (10., GREY),
                3 | 9 => (7., DIM),
                _ => (4., DUSK),
            };
            ruler = ruler.child(el().absolute((w * i as f32 / 12.).min(w - 1.), 29.).size(1., tall).fill(c(ink)));
        }
        let number = row()
            .h(58.)
            .center_y()
            .gap(8.)
            .child(display(&self.value.to_string(), 36., WHITE))
            .child(txt(self.unit, 14., DIM).pt(12.));
        let ruler = ruler
            .child(el().absolute(0., 15.).size(w, 2.).fill(c(DUSK)))
            .child(el().absolute(0., 14.).size(at, 4.).radius(2.).fill(c(PINK)))
            .child(el().absolute((at - 3.).clamp(0., w - 6.), 4.).size(6., 24.).radius(3.).fill(c(PINK)));
        col().size(w, 122.).child(txt(self.name, 14., GREY)).child(number).child(ruler)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_stays_on_its_steps_and_in_its_range() {
        let (min, max, step) = (5, 30, 5);
        let v = Value { name: "", value: 15, min, max, step, default: 15, unit: "", set: |_, _, _| {} };
        assert_eq!([-1., 0., 0.49, 1., 2.].map(|x| v.at(x)), [5, 5, 15, 30, 30]);
        assert_eq!([-9, -1, 0, 1, 9].map(|n| v.moved(n)), [5, 10, 15, 20, 30]);
        assert_eq!(v.share(), 0.4);
    }
}
