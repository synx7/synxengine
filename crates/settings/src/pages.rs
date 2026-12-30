//! The title bar and the Wallpapers, Look and Settings pages. `editor` holds the Create page.
use super::{ui::*, *};
use common::{config::Fit, style::Look, update::VERSION};
use rune::{Color, Cx, El, ScrollSpec, col, el, row, text, text_input};
use std::rc::Rc;

/// Height of the title bar.
pub const BAR: f32 = 46.;
/// Space at the left and right of every page.
pub const EDGE: f32 = 40.;
/// Gallery cards: the smallest width, the space between them, and the height of the words below.
const CARD: f32 = 204.;
const GAP: f32 = 20.;
const WORDS: f32 = 58.;
/// Minutes between pieces, and their names.
const CHANGES: [(u32, &str); 4] = [(0, "Never"), (15, "Every 15 minutes"), (60, "Every hour"), (1440, "Every day")];
const FITS: [(Fit, &str, &str); 3] = [
    (Fit::Auto, "Auto", "Arranges scenes again for each monitor"),
    (Fit::Fill, "Fill", "Covers the monitor and crops the rest"),
    (Fit::Whole, "Whole", "Shows everything, with a border"),
];

fn top(s: &State, w: f32) -> El {
    // The glass S is the first letter of the name.
    let mark = el().size(29., 29. * LOGO.1 as f32 / LOGO.0 as f32).pixels(&s.logo);
    let word = text("ynxengine").font(title_font(20.5).tracking(-0.45)).color(c(WHITE));
    let logo = row().w(168.).h(BAR).pt(1.).gap(2.).center_y().label(TITLE).child(mark).child(word);
    let mut bar = row().absolute(0., 0.).size(w, BAR).window_drag().center_y().child(el().w(20.)).child(logo);
    for (name, page, width) in [
        ("Wallpapers", Page::Wallpapers, 98.),
        ("Look", Page::Look, 58.),
        ("Create", Page::Create, 70.),
        ("Settings", Page::Settings, 82.),
    ] {
        bar = bar.child(link(name, name, page == s.page, move |s, _| s.open(page)).pt(3.).w(width));
    }
    bar = bar.child(el().grow(1.));
    if s.page == Page::Look && !s.keeps_look() {
        let changed = s.draft.style != Style::default();
        let (fill, ink) = if changed { (PINK, INK) } else { (PANEL, GREY) };
        let reset = press("reset", "Reset to stock", |s, _| {
            s.chars = TextEdit::default();
            s.restyle(|style| *style = Style::default());
        });
        bar = bar
            .child(reset.size(116., 28.).center().radius(14.).fill(c(fill)).child(txt("Reset to stock", 12., ink)))
            .child(el().w(24.));
    }
    let (on, label) = (s.running, if s.running { "Wallpaper on" } else { "Wallpaper off" });
    let power = press("power", "Wallpaper", |s, _| s.power())
        .role("switch")
        .checked(on)
        .h(40.)
        .w(98.)
        .gap(8.)
        .child(dot(on))
        .child(txt(label, 12., if on { WHITE } else { GREY }));
    bar = bar.child(power).child(el().w(20.));
    for (i, name) in ["Minimize", "Maximize", "Close"].into_iter().enumerate() {
        let stroke = |angle: f32| el().size(15., 1.).absolute(0., 7.).rotate(angle).fill(c(GREY));
        let shape = match i {
            0 => el().size(10., 1.).fill(c(GREY)),
            1 => el().size(10., 10.).radius(2.).border(1., c(GREY)),
            _ => {
                let turn = std::f32::consts::FRAC_PI_4;
                el().size(16., 16.).child(stroke(turn)).child(stroke(-turn))
            }
        };
        let button = press(name, name, move |_, tx| match i {
            0 => tx.minimize(),
            1 => tx.toggle_maximized(),
            _ => tx.quit(),
        });
        let hover = c(if i == 2 { 0x9c2428 } else { LINE });
        bar = bar.child(button.size(BAR, BAR).center().hover(hover).child(shape));
    }
    bar
}

/// The chosen piece at the top of a page, playing, with a title and actions on it.
fn hero(s: &State, w: f32, h: f32, title: &str, about: El, actions: El) -> El {
    let picture = el().key("hero").size(w, h).pixels(&s.hero.picture).on_layout_tx(|s: &mut State, at, tx| {
        // Draw as many pixels as the screen will show.
        let size = [at[2], at[3]].map(|n| (n * tx.scale()).round() as u32).into();
        if s.hero.size != size {
            s.hero.size = size;
            s.preview();
        }
        tx.live_only();
    });
    // Long titles get smaller, so that they end before the button.
    let space = w - EDGE * 2. - 360.;
    let size = (space / title.chars().count().max(1) as f32 / 0.7).clamp(34., 60.);
    let hero = el()
        .size(w, h)
        .child(picture)
        .child(display(title, size, WHITE).w(space).truncate().absolute(EDGE, h - 74. - size * 1.15))
        .child(about.h(30.).center_y().absolute(EDGE, h - 64.))
        .child(
            row().absolute(w - EDGE - 520., h - 100.).size(520., 56.).center_y().justify_end().gap(24.).child(actions),
        );
    if s.screens.len() > 1 { hero.child(desk(s).absolute(w - EDGE - DESK.0, BAR + 14.)) } else { hero }
}

/// The user's monitors as they stand. Press one to change it alone, and again for all of them.
fn desk(s: &State) -> El {
    let mut desk = el().size(DESK.0, DESK.1 + 24.);
    for (i, screen) in s.screens.iter().enumerate() {
        let (w, h) = (screen.view.size.0 as f32, screen.view.size.1 as f32);
        let on = s.target.is_none_or(|n| n == i);
        desk = desk.child(
            press(&format!("screen-{i}"), &format!("Monitor {}", i + 1), move |s, _| {
                s.target = if s.target == Some(i) { None } else { Some(i) };
                s.preview();
            })
            .checked(on)
            .size(w + 6., h + 6.)
            .absolute(screen.at.0 - 3., screen.at.1 - 3.)
            .radius(7.)
            .fill(c(BG))
            .border(1.5, c(if on { PINK } else { DUSK }))
            .child(
                el().size(w, h).absolute(3., 3.).radius(4.).pixels(&screen.view.picture).opacity(if on {
                    1.
                } else {
                    0.5
                }),
            ),
        );
    }
    let label = s.target.map_or("All monitors".to_string(), |i| format!("Only monitor {}", i + 1));
    // Readable on a bright wallpaper too.
    let label = row().h(20.).px(8.).center_y().radius(10.).fill(c(BG).alpha(0.7)).child(txt(&label, 12., WHITE));
    desk.child(row().absolute(0., DESK.1 + 2.).size(DESK.0, 24.).center_y().justify_end().child(label))
}

/// The large picture leaves most of a small window to the page below it.
fn hero_height(h: f32) -> f32 {
    (h * 0.42).clamp(320., 640.).round()
}

fn wallpapers(s: &State, w: f32, h: f32) -> El {
    let page = col().size(w, h);
    let Some(p) = s.piece(s.slug_on(s.target)).map(|i| &s.pieces[i]) else { return page };
    let about = txt(&format!("{}  \u{b7}  {}", p.category, p.note), 14., GREY).max_w(w - EDGE * 2. - 500.).truncate();
    let mut actions = row().center_y().gap(24.);
    if p.category == MINE {
        if let Some(error) = s.project_error {
            actions = actions.child(txt(error, 14., PINK));
        }
        actions = editor::actions(s, actions);
    } else {
        actions = actions.child(link("surprise", "Surprise me", true, |s, _| s.surprise()));
    }
    let actions = actions.child(if s.running && s.draft == s.saved {
        done("On your desktop", 210.)
    } else {
        pill("set", "Set as wallpaper", 210., |s, _| s.apply())
    });
    page.child(hero(s, w, hero_height(h), &p.name, about, actions))
        .child(row().w_full().px(EDGE).pt(8.).pb(10.).gap(24.).items_start().child(categories(s, w)).child(search(s)))
        .child(shelf(s, w))
}

fn search(s: &State) -> El {
    field(220.).child(
        text_input(&s.query, font(14.))
            .key("query")
            .label("Search wallpapers")
            .single_line()
            .grow(1.)
            .color(c(WHITE))
            .placeholder("Search", c(DIM))
            .on_edit(|s: &mut State| &mut s.query),
    )
}

fn categories(s: &State, w: f32) -> El {
    let entry = |name: Option<&'static str>, count: usize| {
        let on = s.category == name;
        let label = name.unwrap_or("All");
        press(label, label, move |s, _| (s.category, s.all_categories) = (name, false))
            .role("tab")
            .checked(on)
            .h(38.)
            .gap(6.)
            .pr(22.)
            .child(txt(label, 14., if on { WHITE } else { GREY }))
            .child(txt(&count.to_string(), 12., if on { PINK } else { DIM }))
    };
    // Nothing here scrolls sideways, because a mouse wheel cannot. Closed, one line holds the
    // largest categories and always the chosen one.
    let count = s.pieces.iter().filter(|p| p.category == MINE).count();
    let mut names = s.categories.clone();
    if !s.all_categories {
        let shown = ((w - EDGE * 2. - 244.) / 118.) as usize - 2 - usize::from(count > 0);
        if let Some(at) = names.iter().position(|c| Some(c.0) == s.category)
            && at >= shown
        {
            names.swap(at, shown - 1);
        }
        names.truncate(shown);
    }
    let mut line = row().grow(1.).min_w(0.).flex_wrap().child(entry(None, s.pieces.len()));
    line = line.child(entry(Some(FAVORITES), s.saved.favorites.len()));
    if count > 0 {
        line = line.child(entry(Some(MINE), count));
    }
    for (name, n) in names {
        line = line.child(entry(Some(name), n));
    }
    let more = if s.all_categories { "Less" } else { "More" };
    line.child(link("more", more, true, |s, _| s.all_categories = !s.all_categories))
}

fn shelf(s: &State, w: f32) -> El {
    let found = Rc::new(s.found());
    if found.is_empty() {
        let nothing = if s.category == Some(FAVORITES) && s.query.text.is_empty() {
            "Press the heart below a picture to keep it here."
        } else {
            "No wallpaper matches that search."
        };
        return row().w_full().px(EDGE).pt(20.).child(txt(nothing, 14., DIM));
    }
    let space = w - EDGE * 2.;
    let columns = ((space + GAP) / (CARD + GAP)) as usize;
    let width = ((space + GAP) / columns as f32 - GAP).floor();
    let line_height = (width * 9. / 16.).round() + WORDS;
    let keys = found.clone();
    let rows = col().key("rows").w_full().virtual_rows(
        found.len().div_ceil(columns),
        line_height,
        move |s: &State, i| s.pieces[keys[i * columns]].slug.to_string().into(),
        move |s: &State, i| {
            let line = found.iter().skip(i * columns).take(columns);
            line.fold(row().h(line_height).px(EDGE).gap(GAP), |r, &p| r.child(card(s, p, width)))
        },
    );
    col().key("shelf").w_full().grow(1.).min_h(0.).scroll(ScrollSpec::default()).child(rows)
}

fn card(s: &State, index: usize, w: f32) -> El {
    let p = &s.pieces[index];
    let slug = p.slug.as_ref();
    let chosen = s.slug_on(s.target) == slug;
    let live = s.running && (s.saved.piece == slug || s.saved.monitors.values().any(|v| v == slug));
    let h = (w * 9. / 16.).round();
    let frame = el().size(w, h).absolute(0., 0.).radius(8.).hover(Color::WHITE.alpha(0.07));
    let frame = if chosen { frame.border(2., c(PINK)) } else { frame };
    let picture = el().size(w, h).radius(8.).fill(c(PANEL)).pixels(&s.thumb(index)).child(frame);
    let marked = s.saved.favorites.iter().any(|f| f == slug);
    let sign = if marked { "\u{2665}" } else { "\u{2661}" };
    let heart = press("heart", "Favourite", move |s, _| s.mark(&s.pieces[index].slug.clone()))
        .checked(marked)
        .size(30., 34.)
        .justify_end()
        .child(txt(sign, 17., if marked { PINK } else { DIM }));
    let about = row().center_y().gap(7.);
    let about = if live {
        about.child(dot(true)).child(txt("On your desktop", 12., PINK))
    } else {
        about.child(txt(p.category, 12., DIM))
    };
    let words = col()
        .w(w - 34.)
        .gap(1.)
        .child(txt(&p.name, 14., if chosen { WHITE } else { 0xcfc4ca }).w(w - 34.).truncate())
        .child(about);
    press(slug, &p.name, move |s, _| s.click(index))
        .checked(chosen)
        .w(w)
        .child(col().w(w).gap(7.).child(picture).child(row().w(w).justify_between().child(words).child(heart)))
}

/// How wallpapers are drawn: halftone dots, characters, digits and so on.
fn look(s: &State, w: f32, h: f32) -> El {
    let style = &s.draft.style;
    let name = s.piece(s.slug_on(s.target)).map_or("", |i| &s.pieces[i].name);
    let page = col().size(w, h).scroll(ScrollSpec::default());
    // The controls take 300 points. The picture has the rest, because the look is what matters here.
    let tall = (h - 300.).clamp(300., 720.);
    if s.keeps_look() {
        let about = txt("Your own art keeps the look that you gave it in Create.", 14., GREY);
        return page.child(hero(s, w, tall, name, about, row()));
    }
    let custom = !style.chars.is_empty();
    let title = if custom { "Your characters" } else { style.look.names().0 };
    let about = txt(&format!("Shown on {name}. Changes go to your desktop at once."), 14., GREY);

    let mut looks = row().w_full().flex_wrap().center_y();
    for look in Look::ALL {
        let chosen = style.look == look && !custom;
        looks = looks.child(option(look.names().2, look.names().0, chosen, move |s, _| {
            s.chars = TextEdit::default();
            s.restyle(|style| (style.look, style.chars) = (look, String::new()));
        }));
    }
    let chars = text_input(&s.chars, font(15.).mono())
        .key("chars")
        .label("Your own characters")
        .single_line()
        .grow(1.)
        .color(c(if custom { PINK } else { WHITE }))
        .placeholder("Your characters", c(DIM))
        .on_edit(|s: &mut State| &mut s.chars)
        .on_input_change(|s: &mut State, _| {
            let chars = clean_chars(&s.chars.text);
            s.restyle(|style| style.chars = chars.clone());
        });

    let gap = 32.;
    let width = (w - EDGE * 2. - gap * 3.) / 4.;
    macro_rules! value {
        ($name:literal, $field:ident, $min:literal, $max:literal, $step:literal) => {
            Value {
                name: $name,
                value: style.$field,
                min: $min,
                max: $max,
                step: $step,
                default: Style::default().$field,
                unit: "%",
                set: |s, v, held| {
                    s.draft.style.$field = v;
                    if !held {
                        s.restyle(|style| style.$field = v);
                    }
                },
            }
            .large(width)
        };
    }
    let rulers = row()
        .gap(gap)
        .child(value!("Density", density, 50, 300, 10))
        .child(value!("Dot size", dot_size, 15, 140, 5))
        .child(value!("Contrast", contrast, 0, 100, 5))
        .child(value!("Speed", speed, 50, 200, 25));
    let half = |key: &str, name: &str, note: &str, on: bool, flip: fn(&mut Style)| {
        col().w(width * 2. + gap).child(switch(key, name, on, move |s, _| s.restyle(flip))).child(txt(note, 14., DIM))
    };
    let switches = row()
        .gap(gap)
        .child(half("mono", "One colour", "Draws the whole picture in one colour.", style.one_color, |x| {
            x.one_color = !x.one_color
        }))
        .child(half("text", "Redraw text too", "Also changes words and line art.", style.restyle_text, |x| {
            x.restyle_text = !x.restyle_text
        }));
    page.child(hero(s, w, tall, title, about, row())).child(
        col()
            .px(EDGE)
            .gap(18.)
            .child(looks.child(field(170.).child(chars)))
            .child(rulers)
            .child(switches)
            .child(el().h(20.)),
    )
}

fn settings(s: &State, w: f32, h: f32) -> El {
    let half = (w - EDGE * 2. - 60.) / 2.;
    let mut fits = col().child(section("Picture fit", "How a wallpaper fills your monitors."));
    fits = fits.child(el().h(10.));
    for (fit, name, note) in FITS {
        fits = fits.child(radio(name, name, note, s.saved.fit == fit, move |s, _| s.change(|c| c.fit = fit)));
    }
    let mut every = col().child(section("Change the wallpaper", "Picks another one by itself."));
    every = every.child(el().h(10.));
    for (minutes, name) in CHANGES {
        let chosen = s.saved.change_every == minutes;
        every = every.child(radio(name, name, "", chosen, move |s, _| s.change(|c| c.change_every = minutes)));
    }
    every = every.child(el().h(8.)).child(switch("only", "Only from my favourites", s.saved.only_favorites, |s, _| {
        let on = !s.saved.only_favorites;
        s.change(|c| c.only_favorites = on);
    }));

    let fps = Value {
        name: "Frames per second",
        value: s.draft.max_fps,
        min: 5,
        max: 30,
        step: 5,
        default: Config::default().max_fps,
        unit: "",
        set: |s, v, held| {
            s.draft.max_fps = v;
            if !held {
                s.change(|c| c.max_fps = v);
            }
        },
    };
    let power = col()
        .child(section("Power", "Fewer frames use less of your processor."))
        .child(el().h(14.))
        .child(fps.slim(half))
        .child(el().h(6.))
        .child(switch("battery", "Pause on battery", s.saved.pause_on_battery, |s, _| {
            let on = !s.saved.pause_on_battery;
            s.change(|c| c.pause_on_battery = on);
        }))
        .child(switch("autostart", "Start with Windows", s.autostart, |s, _| {
            autostart::set(!s.autostart);
            s.autostart = autostart::is_on();
        }));

    let mut words = "Looks for a new version after the start and every six hours.".to_string();
    let mut action = Some(link("check", "Check now", true, |s, _| s.check_updates()));
    if let Some(report) = &s.update {
        words = report.words();
        if report.replaced() {
            action = Some(link("reopen", "Open it again now", true, |s, tx| s.reopen(tx)));
        } else if report.busy() {
            action = None;
        }
    } else if !s.saved.updates {
        words = "Automatic updates are off.".into();
    }
    let updates = col()
        .child(section("Updates", &format!("This is synxengine {VERSION}.")))
        .child(el().h(8.))
        .child(switch("updates", "Update by itself", s.saved.updates, |s, _| {
            let on = !s.saved.updates;
            s.change(|c| c.updates = on);
        }))
        .child(txt(&words, 14., GREY).w(half).max_lines(2))
        .child(action.unwrap_or_else(|| el().h(38.)));

    let left = col().w(half).gap(40.).child(fits).child(every);
    let right = col().w(half).gap(40.).child(power).child(updates);
    col()
        .absolute(EDGE, 66.)
        .size(w - EDGE * 2., h - 70.)
        .scroll(ScrollSpec::default())
        .child(display("Settings", 44., WHITE))
        .child(el().h(28.))
        .child(row().gap(60.).items_start().child(left).child(right))
        .child(el().h(40.))
}

/// Tells on every page that a new version waits for this window to close.
fn notice(s: &State, h: f32) -> Option<El> {
    let report = s.update.as_ref().filter(|r| r.replaced() && s.page != Page::Settings)?;
    let words = format!("synxengine {} is installed. Press here to use it", report.by);
    Some(
        press("notice", "Open the new version", |s, tx| s.reopen(tx))
            .absolute(EDGE, h - 60.)
            .px(18.)
            .h(40.)
            .radius(20.)
            .fill(c(PLUM))
            .child(txt(&words, 14., WHITE)),
    )
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let (w, h) = cx.window_size();
    let page = match s.page {
        Page::Wallpapers => wallpapers(s, w, h),
        Page::Look => look(s, w, h),
        Page::Create => editor::view(s, w, h),
        Page::Settings => settings(s, w, h),
    };
    let root = el().w_full().h_full().fill(c(BG)).child(page).child(top(s, w));
    match notice(s, h) {
        Some(notice) => root.child(notice),
        None => root,
    }
}
