//! Create keeps a separate draft. Only choosing a saved piece can change the desktop.
use super::*;
use common::project::{MOTIONS, PALETTES, Project, SOURCES};

pub(super) struct Editor {
    art: Project,
    name: TextEdit,
    caption: TextEdit,
    chars: TextEdit,
    portrait: bool,
    preview: Pixels,
    jobs: Option<Sender<canvas::Job>>,
    message: String,
    suspended: Option<photo::Suspended>,
    importing: bool,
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
            preview: Pixels::new(),
            jobs: None,
            message: String::new(),
            suspended: None,
            importing: false,
        }
    }

    fn size(&self) -> (u32, u32) {
        if self.portrait { (207, 368) } else { (672, 378) }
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

    pub(super) fn page(&mut self, page: usize) {
        if page == self.page {
            return;
        }
        self.page = page;
        self.held = None;
        self.clicked = None;
        self.deleting = None;
        if page == GALLERY {
            self.preview();
        } else {
            for screen in &mut self.screens {
                if screen.job.take().is_some() {
                    _ = screen.jobs.send(None)
                }
            }
        }
        if page == CREATE {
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
            e.preview = Pixels::new();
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
        if self.page != CREATE {
            return;
        }
        let e = self.editor.as_mut().unwrap();
        e.art.caption = e.caption.text.chars().filter(|c| !c.is_control()).take(64).collect();
        e.art.style.chars = clean_chars(&e.chars.text);
        let job = canvas::Job {
            art: e.art.clone(),
            size: e.size(),
            fit: self.saved.fit,
            fps: if play { self.saved.max_fps.min(10) } else { 0 },
        };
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
                if s.page != CREATE {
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
        self.adjusting = false;
        self.editor = None;
        self.choose(&slug);
        self.page(GALLERY);
    }

    fn edit_art(&mut self) {
        let Some(art) = Project::load(self.slug_on(self.target)) else {
            self.project_error = Some("Could not read the project.");
            return;
        };
        self.editor_mut().load(art);
        self.page(CREATE);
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

pub(super) fn actions(s: &State, t: Theme) -> El {
    let id = s.slug_on(s.target);
    let mut group = row().w_full().gap(8.).center_y();
    if s.deleting.as_deref() == Some(id) {
        group = group.child(button("cancel", "Cancel", t, |s: &mut State| s.deleting = None));
    } else {
        group = group.child(button("edit", "Edit a copy", t, State::edit_art).grow(1.).justify_center());
    }
    if s.saved.piece != id && !s.saved.monitors.values().any(|v| v == id) {
        let label = if s.deleting.as_deref() == Some(id) { "Confirm delete" } else { "Delete" };
        group = group.child(button("delete", label, t, State::delete_art));
    }
    group
}

fn input(
    key: &'static str,
    label: &'static str,
    width: f32,
    get: fn(&mut State) -> &mut TextEdit,
    value: &TextEdit,
    t: Theme,
) -> El {
    row().w(width).h(36.).px(12.).radius(10.).center_y().fill(t.soft).border(1., t.line).child(
        text_input(value, body(14.))
            .key(key)
            .label(label)
            .single_line()
            .grow(1.)
            .color(t.fg)
            .placeholder(label, t.faint)
            .on_edit(get)
            .on_input_change(move |s: &mut State, _| {
                s.editor_mut().message.clear();
                if key != "art-name" {
                    s.refresh_art()
                }
            }),
    )
}

fn chip(label: &'static str, on: bool, t: Theme, press: impl Fn(&mut State) + 'static) -> El {
    row()
        .key(label)
        .role("button")
        .label(label)
        .checked(on)
        .focusable(true)
        .focus_ring(2., 0., t.tint)
        .h(32.)
        .px(12.)
        .center()
        .radius(10.)
        .hover(t.soft)
        .fill(if on { t.primary[1].alpha(0.24) } else { t.soft })
        .border(1., if on { t.primary[0].alpha(0.65) } else { t.line })
        .on_press(press)
        .child(text(label).font(body(13.)).color(if on { t.tint } else { t.muted }))
}

fn controls(s: &State, t: Theme) -> El {
    let e = s.editor.as_ref().unwrap();
    let art = &e.art;
    let line = |name: &str, control: El| {
        row()
            .w_full()
            .h(36.)
            .center_y()
            .justify_between()
            .child(text(name.to_string()).font(body(13.)).color(t.muted))
            .child(control)
    };
    let amount = |name: &'static str, value: u32, min, max, set: fn(&mut Project, u32)| {
        let range = Range { min, max, step: 5, width: 160. };
        let change = slider(name, name, value, range, s.held == Some(name), t, move |s: &mut State, v, held| {
            s.held = held.then_some(name);
            set(&mut s.editor_mut().art, v);
            s.refresh_art()
        });
        let value = row().w(40.).justify_end().child(text(format!("{value}%")).font(MONO).color(t.faint));
        line(name, row().gap(6.).center_y().child(change).child(value))
    };
    let mut sources = row().gap(6.).center_y();
    for (i, &label) in SOURCES.iter().enumerate() {
        sources = sources.child(chip(label, art.source == i, t, move |s| {
            if i == 3 && s.editor_mut().art.image.is_none() {
                s.import();
                return;
            }
            s.editor_mut().art.source = i;
            s.refresh_art()
        }));
    }
    let mut colors = row().gap(10.).center_y();
    let swatches = [0xab7bff, 0xff5fb0, 0x5ac1ff, 0xffa333, 0x42f4b2, 0xffffff];
    for (i, &color) in swatches.iter().enumerate() {
        let dot = el().size(21., 21.).radius(ROUND).fill(Color::srgb(color));
        let dot = if i == 0 { dot.gradient(Color::srgb(0xff9f78), Color::srgb(0x7142ec)) } else { dot };
        colors = colors.child(
            el().key(PALETTES[i])
                .role("radio")
                .label(PALETTES[i])
                .checked(i == art.palette)
                .focusable(true)
                .focus_ring(2., 0., t.tint)
                .size(28., 28.)
                .center()
                .radius(ROUND)
                .border(1.5, if art.palette == i { t.tint } else { Color::TRANSPARENT })
                .on_press(move |s: &mut State| {
                    s.editor_mut().art.palette = i;
                    s.refresh_art()
                })
                .child(dot),
        );
    }
    let mut motions = row().gap(6.);
    for (i, &name) in MOTIONS.iter().enumerate() {
        motions = motions.child(chip(name, i == art.motion, t, move |s| {
            s.editor_mut().art.motion = i;
            s.render_art(true)
        }))
    }
    let speed = [50, 100, 200];
    let speeds = segments(
        "art-speed",
        "Animation speed",
        &["0.5x", "1x", "2x"].map(String::from),
        speed.iter().position(|v| *v == art.style.speed).unwrap_or(1),
        t,
        move |s: &mut State, i| {
            s.editor_mut().art.style.speed = speed[i];
            s.render_art(true)
        },
    );
    let head = |name: &'static str| text(name).font(title(17.)).color(t.fg);
    let mut panel = glass(18., t)
        .w(SIDE)
        .h_full()
        .padding(18.)
        .gap(6.)
        .child(row().w_full().center_y().justify_between().child(head("Picture")).child(chip(
            if e.importing { "Opening..." } else { "Import image" },
            false,
            t,
            State::import,
        )))
        .child(sources);
    if art.source == 3 {
        panel = panel.child(amount("Crop focus", art.focus, 0, 100, |p, n| p.focus = n));
    }
    panel = panel
        .child(el().h(3.))
        .child(head("Colour & detail"))
        .child(line(PALETTES[art.palette], colors))
        .child(amount("Brightness", art.brightness, 0, 200, |p, n| p.brightness = n))
        .child(amount("Contrast", art.style.contrast, 0, 100, |p, n| p.style.contrast = n))
        .child(amount("Density", art.style.density, 50, 300, |p, n| p.style.density = n))
        .child(line(
            "Invert",
            switch("art-invert", "Invert", art.invert, t, |s: &mut State| {
                let e = s.editor_mut();
                e.art.invert = !e.art.invert;
                s.refresh_art()
            }),
        ))
        .child(el().h(3.))
        .child(head("Motion"))
        .child(motions);
    if art.motion != 0 {
        panel = panel.child(line("Speed", speeds))
    }
    panel
        .child(el().grow(1.))
        .child(el().w_full().h(1.).fill(t.line))
        .child(
            text(if e.message.is_empty() { "Saves a new copy in My art.".to_string() } else { e.message.clone() })
                .w(315.)
                .max_lines(2)
                .font(body(13.))
                .color(if e.message.is_empty() { t.faint } else { t.tint }),
        )
        .child(metal("save-art", "Save to gallery", t, State::save_art).w_full().justify_between())
}

pub(super) fn view(s: &State, t: Theme) -> El {
    let e = s.editor.as_ref().unwrap();
    let name = input("art-name", "Wallpaper name", 250., |s| &mut s.editor_mut().name, &e.name, t);
    let orientation = segments(
        "orientation",
        "Preview shape",
        &["Landscape", "Portrait"].map(String::from),
        usize::from(e.portrait),
        t,
        |s: &mut State, i| {
            s.editor_mut().portrait = i == 1;
            s.refresh_art()
        },
    );
    let play = if e.art.motion == 0 {
        text("Still").font(body(13.)).color(t.faint)
    } else {
        chip("Play once", false, t, |s| s.render_art(true))
    };
    let bar = row().w_full().h(40.).center_y().gap(10.).child(name).child(el().grow(1.)).child(orientation).child(play);
    let (w, h) = e.size();
    let canvas = el()
        .w_full()
        .h(390.)
        .center()
        .radius(14.)
        .border(1., t.line)
        .fill(Color::srgb(0x060407))
        .child(el().size(w as f32, h as f32).radius(9.).pixels(&e.preview));
    let mut looks = row().w_full().flex_wrap().gap(6.);
    for look in Look::ALL.into_iter().skip(1) {
        let selected = e.art.style.look == look && e.art.style.chars.is_empty();
        looks = looks.child(chip(look.names().0, selected, t, move |s| {
            s.editor_mut().chars = TextEdit::default();
            s.editor_mut().art.style.look = look;
            s.refresh_art()
        }));
    }
    looks = looks.child(input("art-chars", "Custom characters", 162., |s| &mut s.editor_mut().chars, &e.chars, t));
    let caption = input("art-caption", "Add text", 245., |s| &mut s.editor_mut().caption, &e.caption, t);
    let value = |name: &'static str, v, min, max, set: fn(&mut Project, u32)| {
        let range = Range { min, max, step: 5, width: 113. };
        row().gap(8.).center_y().child(text(name).font(body(13.)).color(t.muted)).child(slider(
            name,
            name,
            v,
            range,
            s.held == Some(name),
            t,
            move |s: &mut State, n, held| {
                s.held = held.then_some(name);
                set(&mut s.editor_mut().art, n);
                s.refresh_art()
            },
        ))
    };
    let text_bar = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(caption)
        .child(value("Text size", e.art.size, 10, 100, |p, n| p.size = n))
        .child(value("Height", e.art.position, 0, 100, |p, n| p.position = n));
    let reset = chip("Reset", false, t, |s| {
        s.editor_mut().load(Project::default());
        s.refresh_art()
    });
    let title = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(text("Look & text").font(title(17.)).color(t.fg))
        .child(reset);
    let left = col().w(700.).h_full().gap(12.).child(bar).child(canvas).child(title).child(looks).child(text_bar);
    row().w_full().grow(1.).min_h(0.).padding(20.).gap(20.).child(left).child(controls(s, t))
}
