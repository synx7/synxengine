//! Create keeps a separate draft. Only choosing a saved piece can change the desktop.
use super::{pages::EDGE, ui::*, *};
use common::{
    project::{MOTIONS, PALETTES, Project, SOURCES},
    style::Look,
};
use rune::{Color, El, ScrollSpec, col, el, row, text_input};

/// The colour of each palette. The first one is a mix.
const SWATCHES: [u32; 6] = [0xab7bff, 0xff5fb0, 0x5ac1ff, 0xffa333, 0x42f4b2, 0xffffff];
const SPEEDS: [(u32, &str); 3] = [(50, "Half speed"), (100, "Normal"), (200, "Double")];

pub(super) struct Editor {
    art: Project,
    name: TextEdit,
    caption: TextEdit,
    chars: TextEdit,
    portrait: bool,
    /// The space for the preview, in pixels.
    stage: (u32, u32),
    preview: Pixels,
    jobs: Option<Sender<canvas::Job>>,
    message: String,
    suspended: Option<photo::Suspended>,
    importing: bool,
}

/// One clear pixel. A picture without any does not show up when its first pixels arrive.
fn blank() -> Pixels {
    Pixels::from_rgba(1, 1, vec![0; 4])
}

impl Editor {
    pub fn new() -> Self {
        let art = Project::default();
        Self {
            name: TextEdit::new(&art.name),
            caption: TextEdit::default(),
            chars: TextEdit::default(),
            art,
            portrait: false,
            stage: (0, 0),
            preview: blank(),
            jobs: None,
            message: String::new(),
            suspended: None,
            importing: false,
        }
    }

    /// The largest picture in the shape of a monitor that fits the space.
    fn size(&self) -> (u32, u32) {
        let (across, down) = if self.portrait { (9, 16) } else { (16, 9) };
        let n = (self.stage.0 / across).min(self.stage.1 / down);
        (n * across, n * down)
    }

    fn load(&mut self, art: Project) {
        self.suspended = None;
        self.name = TextEdit::new(&art.name);
        self.caption = TextEdit::new(&art.caption);
        self.chars = TextEdit::new(&art.style.chars);
        self.art = art;
        self.message.clear();
    }
}

impl State {
    fn editor_mut(&mut self) -> &mut Editor {
        self.editor.get_or_insert_with(|| Box::new(Editor::new()))
    }

    /// The piece on the large picture was made in Create, and keeps its own look.
    pub(super) fn keeps_look(&self) -> bool {
        project::is_project(self.slug_on(self.target))
    }

    pub(super) fn open(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        self.page = page;
        self.clicked = None;
        self.deleting = None;
        self.preview();
        if page == Page::Create {
            let e = self.editor_mut();
            if let Some(photo) = e.suspended.take() {
                e.art.image = photo.restore();
                if e.art.image.is_none() {
                    e.art.source = 0;
                    e.message = "Please import the photo again.".into()
                }
            }
            self.refresh_art();
        } else if let Some(e) = &mut self.editor {
            // The thread owns the raster and loop. Disconnect it and release the displayed frame.
            e.jobs = None;
            e.preview = blank();
            if let Some(img) = &e.art.image
                && let Ok(temp) = photo::Suspended::store(img)
            {
                e.suspended = Some(temp);
                e.art.image = None;
            }
        }
    }

    fn refresh_art(&mut self) {
        self.render_art(false)
    }

    fn render_art(&mut self, play: bool) {
        if self.page != Page::Create {
            return;
        }
        let (fit, fps) = (self.saved.fit, self.saved.max_fps);
        let e = self.editor_mut();
        if e.size().0 == 0 {
            return;
        }
        e.art.caption = e.caption.text.chars().filter(|c| !c.is_control()).take(64).collect();
        e.art.style.chars = clean_chars(&e.chars.text);
        let job = canvas::Job { art: e.art.clone(), size: e.size(), fit, fps: if play { fps.min(10) } else { 0 } };
        let tx = e.jobs.get_or_insert_with(|| canvas::start(e.preview.clone()));
        _ = tx.send(job);
    }

    fn import(&mut self) {
        if self.editor_mut().importing {
            return;
        }
        let Some(handle) = self.handle.clone() else { return };
        self.editor_mut().importing = true;
        self.editor_mut().message.clear();
        std::thread::spawn(move || {
            let result = photo::choose();
            handle.update(move |s, _| {
                let Some(e) = s.editor.as_mut() else { return };
                e.importing = false;
                if s.page != Page::Create {
                    return;
                }
                match result {
                    Ok(Some((name, img))) => {
                        if e.name.text == Project::default().name || e.name.text.is_empty() {
                            e.name = TextEdit::new(&name)
                        }
                        e.art.image = Some(img);
                        e.art.source = 3;
                        e.art.focus = 50;
                        s.refresh_art();
                    }
                    Ok(None) => {}
                    Err(msg) => e.message = msg.into(),
                }
            });
        });
    }

    fn save_art(&mut self) {
        let e = self.editor.as_mut().unwrap();
        e.art.name = e.name.text.trim().to_owned();
        if e.art.name.is_empty() || e.art.name.chars().count() > 40 {
            e.message = "Give your wallpaper a name of 1 to 40 characters.".into();
            return;
        }
        if e.caption.text.chars().count() > 64 {
            e.message = "Use up to 64 characters for the text.".into();
            return;
        }
        if e.art.source == 2 && e.art.caption.trim().is_empty() {
            e.message = "Add text or choose a picture first.".into();
            return;
        }
        let Ok(slug) = e.art.save() else {
            e.message = "Could not save your wallpaper. Check free disk space.".into();
            return;
        };
        e.message.clear();
        self.pieces.push(Piece::custom((slug.clone(), e.art.name.clone())));
        self.query = TextEdit::default();
        self.category = Some(MINE);
        self.all_categories = false;
        self.editor = None;
        self.choose(&slug);
        self.open(Page::Wallpapers);
    }

    fn edit_art(&mut self) {
        let Some(art) = Project::load(self.slug_on(self.target)) else {
            self.project_error = Some("Could not read the project.");
            return;
        };
        self.editor_mut().load(art);
        self.open(Page::Create);
    }

    fn delete_art(&mut self) {
        self.sync();
        let id = self.slug_on(self.target).to_string();
        if self.saved.piece == id || self.saved.monitors.values().any(|v| *v == id) {
            return;
        }
        if self.deleting.as_ref() != Some(&id) {
            self.deleting = Some(id);
            return;
        }
        if project::remove(&id).is_err() {
            self.project_error = Some("Could not delete the project.");
            return;
        }
        self.deleting = None;
        self.pieces.retain(|p| p.slug != id);
        self.thumbs.borrow_mut().1.clear();
        self.draft.piece.clone_from(&self.saved.piece);
        self.draft.monitors.clone_from(&self.saved.monitors);
        if self.saved.favorites.contains(&id) {
            self.mark(&id)
        }
        if !self.pieces.iter().any(|p| p.category == MINE) {
            self.category = None
        }
        self.preview();
    }
}

/// What can be done with the user's own piece, next to the main button.
pub(super) fn actions(s: &State, line: El) -> El {
    let id = s.slug_on(s.target);
    let deleting = s.deleting.as_deref() == Some(id);
    let used = s.saved.piece == id || s.saved.monitors.values().any(|v| v == id);
    let line = if used {
        line
    } else if deleting {
        line.child(link("cancel", "Keep it", false, |s, _| s.deleting = None)).child(link(
            "delete",
            "Delete for good",
            true,
            |s, _| s.delete_art(),
        ))
    } else {
        line.child(link("delete", "Delete", false, |s, _| s.delete_art()))
    };
    if deleting { line } else { line.child(link("edit", "Edit a copy", true, |s, _| s.edit_art())) }
}

fn input(key: &'static str, label: &'static str, get: fn(&mut State) -> &mut TextEdit, value: &TextEdit) -> El {
    text_input(value, font(14.))
        .key(key)
        .label(label)
        .single_line()
        .grow(1.)
        .color(c(WHITE))
        .placeholder(label, c(DIM))
        .on_edit(get)
        .on_input_change(|s: &mut State, _| {
            s.editor_mut().message.clear();
            s.refresh_art()
        })
}

fn slider(name: &'static str, value: u32, range: (u32, u32), default: u32, set: fn(&mut State, u32, bool)) -> Value {
    Value { name, value, min: range.0, max: range.1, step: 5, default, unit: "%", set }
}

fn controls(e: &Editor, w: f32) -> El {
    let art = &e.art;
    let new = Project::default();
    let mut sources = row().flex_wrap();
    for (i, &label) in SOURCES.iter().enumerate() {
        sources = sources.child(option(label, label, art.source == i, move |s, _| {
            if i == 3 && s.editor_mut().art.image.is_none() {
                return s.import();
            }
            s.editor_mut().art.source = i;
            s.refresh_art()
        }));
    }
    let import = if e.importing { "Opening..." } else { "Import a photo" };
    let mut picture = col()
        .child(row().center_y().justify_between().child(display("Picture", 22., WHITE)).child(link(
            "import",
            import,
            true,
            |s, _| s.import(),
        )))
        .child(sources);
    if art.source == 3 {
        let focus = slider("Crop focus", art.focus, (0, 100), new.focus, |s, v, _| {
            s.editor_mut().art.focus = v;
            s.refresh_art()
        });
        picture = picture.child(focus.slim(w));
    }

    let mut colors = row().h(38.).gap(12.).center_y();
    for (i, &color) in SWATCHES.iter().enumerate() {
        let dot = el().size(20., 20.).radius(10.).fill(c(color));
        let dot = if i == 0 { dot.gradient(c(0xff9f78), c(0x7142ec)) } else { dot };
        colors = colors.child(
            press(PALETTES[i], PALETTES[i], move |s, _| {
                s.editor_mut().art.palette = i;
                s.refresh_art()
            })
            .role("radio")
            .checked(i == art.palette)
            .size(28., 28.)
            .center()
            .radius(14.)
            .border(1.5, if art.palette == i { c(PINK) } else { Color::TRANSPARENT })
            .child(dot),
        );
    }
    let colour = col()
        .child(row().h(38.).center_y().justify_between().child(display("Colour", 22., WHITE)).child(txt(
            PALETTES[art.palette],
            14.,
            GREY,
        )))
        .child(colors)
        .child(el().h(4.))
        .child(
            slider("Brightness", art.brightness, (0, 200), new.brightness, |s, v, _| {
                s.editor_mut().art.brightness = v;
                s.refresh_art()
            })
            .slim(w),
        )
        .child(
            slider("Contrast", art.style.contrast, (0, 100), new.style.contrast, |s, v, _| {
                s.editor_mut().art.style.contrast = v;
                s.refresh_art()
            })
            .slim(w),
        )
        .child(
            slider("Density", art.style.density, (50, 300), new.style.density, |s, v, _| {
                s.editor_mut().art.style.density = v;
                s.refresh_art()
            })
            .slim(w),
        )
        .child(switch("art-invert", "Invert", art.invert, |s, _| {
            let e = s.editor_mut();
            e.art.invert = !e.art.invert;
            s.refresh_art()
        }));

    let mut motions = row().flex_wrap();
    for (i, &name) in MOTIONS.iter().enumerate() {
        motions = motions.child(option(name, name, i == art.motion, move |s, _| {
            s.editor_mut().art.motion = i;
            s.render_art(true)
        }));
    }
    let mut motion = col().child(row().h(38.).center_y().child(display("Motion", 22., WHITE))).child(motions);
    if art.motion != 0 {
        let mut speeds = row();
        for (percent, name) in SPEEDS {
            speeds = speeds.child(option(name, name, art.style.speed == percent, move |s, _| {
                s.editor_mut().art.style.speed = percent;
                s.render_art(true)
            }));
        }
        motion = motion.child(speeds);
    }
    col().w(w).gap(14.).child(picture).child(colour).child(motion).child(el().h(10.))
}

pub(super) fn view(s: &State, w: f32, h: f32) -> El {
    let Some(e) = &s.editor else { return el() };
    let side = 320.;
    let left = w - EDGE * 2. - side - 48.;
    let name = text_input(&e.name, title_font(30.))
        .key("art-name")
        .label("Wallpaper name")
        .single_line()
        .grow(1.)
        .color(c(WHITE))
        .placeholder("Name your wallpaper", c(DIM))
        .on_edit(|s: &mut State| &mut s.editor_mut().name)
        .on_input_change(|s: &mut State, _| s.editor_mut().message.clear());
    let mut bar = row().w_full().h(52.).center_y().child(name);
    if e.art.motion != 0 {
        bar = bar.child(link("play", "Play once", true, |s, _| s.render_art(true)).pr(22.));
    }
    for (label, portrait) in [("Landscape", false), ("Portrait", true)] {
        bar = bar.child(option(label, label, e.portrait == portrait, move |s, _| {
            s.editor_mut().portrait = portrait;
            s.refresh_art()
        }));
    }
    let stage = row()
        .w_full()
        .grow(1.)
        .min_h(0.)
        .center()
        .radius(10.)
        .fill(c(0x0d080b))
        .on_layout_tx(|s: &mut State, at, tx| {
            let stage = [at[2], at[3]].map(|n| (n * tx.scale()) as u32).into();
            if s.editor_mut().stage != stage {
                s.editor_mut().stage = stage;
                s.refresh_art();
            }
        })
        // The picture has the size of its pixels. Scale it back to points on a scaled monitor.
        .child(el().w_full().h_full().radius(8.).pixels_fit(&e.preview, rune::SurfaceFit::Fit));
    let mut looks = row().w_full().flex_wrap().center_y();
    for look in Look::ALL.into_iter().skip(1) {
        let chosen = e.art.style.look == look && e.art.style.chars.is_empty();
        looks = looks.child(option(look.names().2, look.names().0, chosen, move |s, _| {
            let e = s.editor_mut();
            e.chars = TextEdit::default();
            e.art.style.look = look;
            s.refresh_art()
        }));
    }
    let third = (left - 40.) / 3.;
    let new = Project::default();
    let words = row()
        .w_full()
        .gap(20.)
        .items_end()
        .child(
            col()
                .gap(8.)
                .child(field(third).child(input(
                    "art-chars",
                    "Your characters",
                    |s| &mut s.editor_mut().chars,
                    &e.chars,
                )))
                .child(field(third).child(input(
                    "art-caption",
                    "Add text",
                    |s| &mut s.editor_mut().caption,
                    &e.caption,
                ))),
        )
        .child(
            slider("Text size", e.art.size, (10, 100), new.size, |s, v, _| {
                s.editor_mut().art.size = v;
                s.refresh_art()
            })
            .slim(third),
        )
        .child(
            slider("Text height", e.art.position, (0, 100), new.position, |s, v, _| {
                s.editor_mut().art.position = v;
                s.refresh_art()
            })
            .slim(third),
        );
    let picture = col().w(left).h_full().gap(12.).child(bar).child(stage).child(looks).child(words);

    let (message, ink) =
        if e.message.is_empty() { ("Saves a new copy in My art.", DIM) } else { (e.message.as_str(), PINK) };
    let save = col().gap(8.).child(txt(message, 14., ink).w(side).max_lines(2)).child(
        row().center_y().gap(24.).child(pill("save-art", "Save to my art", 210., |s, _| s.save_art())).child(link(
            "art-reset",
            "Start over",
            false,
            |s, _| {
                s.editor_mut().load(Project::default());
                s.refresh_art()
            },
        )),
    );
    let controls =
        col().key("art-controls").w_full().grow(1.).min_h(0.).scroll(ScrollSpec::default()).child(controls(e, side));
    let side = col().w(side).h_full().gap(12.).child(controls).child(save);
    row().absolute(EDGE, 62.).size(w - EDGE * 2., h - 62. - 28.).gap(48.).child(picture).child(side)
}
