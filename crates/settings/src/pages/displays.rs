//! Screens: arrange them by dragging, choose how they're used, keep profiles.
//!
//! Everything is edited as a draft. Apply hands it to `papershell displays try`,
//! which takes it back after 15 seconds unless it's kept.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{cairo, gdk, glib, prelude::*};
use papershell_core::displays::layout::{self, Target, Use};
use papershell_core::displays::pending;
use papershell_core::displays::profiles::{self, File, Profile};
use papershell_core::displays::{Mode, Rotation, Screen, Setup, hz, server};
use papershell_core::hotreload;
use papershell_core::state::State;

use super::Page;
use crate::app::App;
use crate::shell;
use crate::widgets::{button, choices, field, icon_button, mono, row, section, segmented, select, text, toggle, wide_row};

const NUMERALS: [&str; 8] = ["一", "二", "三", "四", "五", "六", "七", "八"];
const CANVAS_HEIGHT: i32 = 280;

/// What the page edits.
pub struct Model {
    data: RefCell<Result<Data, String>>,
}

#[derive(Clone)]
struct Data {
    setup: Setup,
    file: File,
    /// The screens as they are.
    now: Vec<Target>,
    /// The screens as they'd be.
    draft: Vec<Target>,
    /// The last layout with several screens side by side, to come back to.
    home: Vec<Target>,
    selected: usize,
    /// Profile being edited: the one in use, else a new one.
    name: String,
    in_use: bool,
}

impl Data {
    fn read() -> Result<Data, String> {
        let setup = server::read()?;
        let file = profiles::load()?;
        let now = layout::current(&setup);
        // The profile in use is the one that fits and looks like this.
        let mut name = profiles::default_name(&setup.screens, &file.profiles);
        let mut in_use = false;
        let mut home = now.clone();
        let mut fitting: Vec<_> =
            file.profiles.iter().filter_map(|p| p.matches(&setup.screens).map(|m| (p, m))).collect();
        fitting.sort_by_key(|(p, m)| (m.fit, std::cmp::Reverse(p.last_used)));
        for (p, m) in &fitting {
            let t = layout::resolve(p, m, &setup).0;
            if t == now && !in_use {
                (name, in_use) = (p.name.clone(), true);
            }
        }
        if layout::in_use(&setup, &now) != Some(Use::Extend) {
            let extended = fitting
                .iter()
                .map(|(p, m)| layout::resolve(p, m, &setup).0)
                .find(|t| layout::in_use(&setup, t) == Some(Use::Extend));
            home = extended.unwrap_or(home);
        }
        let selected = now.iter().position(|t| t.main).unwrap_or(0);
        Ok(Data { draft: now.clone(), now, home, setup, file, selected, name, in_use })
    }

    fn dirty(&self) -> bool {
        self.draft != self.now
    }

    fn numeral(&self, i: usize) -> String {
        NUMERALS.get(i).map_or_else(|| (i + 1).to_string(), |s| s.to_string())
    }

    fn screen_name(&self, s: &Screen) -> String {
        self.file.name_of(s)
    }
}

impl Model {
    pub fn new() -> Rc<Self> {
        Rc::new(Model { data: RefCell::new(Data::read()) })
    }

    /// Look again, unless that would throw away a draft.
    pub fn refresh(&self) {
        if self.data.borrow().as_ref().is_ok_and(Data::dirty) {
            return;
        }
        self.reload();
    }

    /// Look again, dropping the draft (but not the selection).
    fn reload(&self) {
        let selected = self.data.borrow().as_ref().ok().map(|d| d.selected);
        let mut new = Data::read();
        if let (Ok(d), Some(s)) = (&mut new, selected) {
            if s < d.setup.screens.len() {
                d.selected = s;
            }
        }
        *self.data.borrow_mut() = new;
    }

    /// Names and profiles changed, the screens didn't: keep the draft.
    fn reread_file(&self) -> bool {
        let Ok(fresh) = Data::read() else { return false };
        let mut data = self.data.borrow_mut();
        let Ok(d) = data.as_mut() else { return false };
        if fresh.setup != d.setup {
            return false;
        }
        (d.file, d.name, d.in_use) = (fresh.file, fresh.name, fresh.in_use);
        true
    }

    fn get(&self) -> Result<Data, String> {
        self.data.borrow().clone()
    }

    fn edit(&self, f: impl FnOnce(&mut Data)) {
        if let Ok(d) = self.data.borrow_mut().as_mut() {
            f(d);
            layout::fix_main(&mut d.draft);
            if layout::in_use(&d.setup, &d.draft) == Some(Use::Extend) {
                d.home = d.draft.clone();
            }
        }
    }
}

/// Change the draft and show it.
fn edit(app: &Rc<App>, f: impl FnOnce(&mut Data)) {
    app.displays.edit(f);
    update_bar(app);
    app.rebuild();
}

/// Keep the page in step with the file, the screens and a layout being tried.
pub fn watch(app: &Rc<App>) {
    let weak = Rc::downgrade(app);
    app.add_watch(hotreload::watch(&profiles::path(), Duration::from_millis(120), move || {
        let Some(a) = weak.upgrade() else { return };
        if !a.displays.reread_file() {
            a.displays.refresh();
        }
        if a.page() == Page::Displays {
            a.rebuild();
        }
    }));
    if let Some(d) = gdk::Display::default() {
        let weak = Rc::downgrade(app);
        d.monitors().connect_items_changed(move |_, _, _, _| {
            let weak = weak.clone();
            // Let the server finish; several screens change one after another.
            glib::timeout_add_local_once(Duration::from_millis(600), move || {
                let Some(a) = weak.upgrade() else { return };
                a.displays.refresh();
                if a.page() == Page::Displays {
                    a.rebuild();
                }
            });
        });
    }
    // A layout being tried, and its countdown.
    let weak = Rc::downgrade(app);
    let was = Cell::new(false);
    glib::timeout_add_local(Duration::from_millis(250), move || {
        let Some(a) = weak.upgrade() else { return glib::ControlFlow::Break };
        let waiting = pending::path().exists();
        if waiting || was.get() {
            update_bar(&a);
        }
        if was.replace(waiting) && !waiting {
            // Kept or reverted: either way the screens are the truth now.
            a.displays.reload();
            update_bar(&a);
            if a.page() == Page::Displays {
                a.rebuild();
            }
        }
        glib::ControlFlow::Continue
    });
}

fn update_bar(app: &Rc<App>) {
    let say = |bar: &gtk::Box, s: &str| {
        let l = text(s, "set-title");
        l.set_hexpand(true);
        l.set_valign(gtk::Align::Center);
        bar.append(&l);
    };
    if let Some(p) = pending::load() {
        let left = p.left().as_millis().div_ceil(1000);
        let (keep, back) = (Rc::downgrade(app), Rc::downgrade(app));
        app.set_bar(&format!("pending {left}"), |bar| {
            say(bar, &format!("Keep these changes? Going back in {left} s."));
            bar.append(&button("REVERT", "btn-outline", move || tell(&back, "revert")));
            bar.append(&button("KEEP", "btn-solid", move || tell(&keep, "keep")));
        });
        return;
    }
    let Ok(d) = app.displays.get() else { return app.set_bar("", |_| {}) };
    if !d.dirty() {
        return app.set_bar("", |_| {});
    }
    let problems = layout::check(&d.setup, &d.draft);
    let locked = server::allowed().err();
    let locked = locked.or_else(|| server::refused(&d.setup, &d.draft));
    let first = locked.clone().or(problems.errors.first().or(problems.warnings.first()).cloned());
    let bad = locked.is_some() || !problems.errors.is_empty();
    let (apply, discard) = (Rc::downgrade(app), Rc::downgrade(app));
    app.set_bar(&format!("dirty {first:?}"), |bar| {
        say(bar, first.as_deref().unwrap_or("Not applied yet."));
        bar.append(&button("DISCARD", "btn-outline", move || {
            if let Some(a) = discard.upgrade() {
                a.displays.reload();
                update_bar(&a);
                a.rebuild();
            }
        }));
        let b = button("APPLY", "btn-solid", move || {
            if let Some(a) = apply.upgrade() {
                try_draft(&a);
            }
        });
        b.set_sensitive(!bad);
        bar.append(&b);
    });
}

fn tell(app: &std::rc::Weak<App>, what: &'static str) {
    let Some(a) = app.upgrade() else { return };
    a.tell_shell(&["displays", what]);
}

/// Hand a profile to `papershell displays try`.
fn attempt(app: &Rc<App>, p: &Profile) {
    let input = match p.to_toml() {
        Ok(t) => t,
        Err(e) => return app.complain(&e),
    };
    let weak = Rc::downgrade(app);
    shell::command_with(&["displays", "try"], Some(input), move |r| {
        let Some(a) = weak.upgrade() else { return };
        match r {
            Ok(()) => a.displays.reload(),
            Err(e) => a.complain(&e),
        }
        update_bar(&a);
        a.rebuild();
    });
}

fn try_draft(app: &Rc<App>) {
    if let Ok(d) = app.displays.get() {
        attempt(app, &layout::to_profile(&d.name, &d.setup, &d.draft));
    }
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let d = match app.displays.get() {
        Ok(d) if !d.setup.screens.is_empty() => d,
        Ok(_) => return vec![note("No screen is connected, as far as the X server knows.")],
        Err(e) => return vec![note(&e)],
    };
    update_bar(app);
    let mut out = vec![arrangement(app, &d)];
    if d.setup.screens.len() > 1 {
        out.push(how(app, &d));
    }
    out.push(one(app, &d));
    out.push(saved(app, &d));
    out.push(live(app, &d));
    out
}

fn note(s: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(&text(s, "set-code"));
    b
}

// ───────────────────────────── Arrangement ─────────────────────────────

/// Where the desktop is on the canvas.
#[derive(Clone, Copy)]
struct View {
    scale: f64,
    x: f64,
    y: f64,
}

/// A screen on the canvas: x, y, width, height.
type Area = (f64, f64, f64, f64);

/// Fit all screens; those that are off line up below, at the right.
fn arrange(d: &Data, w: f64, h: f64) -> (View, Vec<Area>) {
    let on: Vec<_> = d.draft.iter().filter_map(|t| t.spot).collect();
    let (x0, y0) = (on.iter().map(|s| s.x).min().unwrap_or(0), on.iter().map(|s| s.y).min().unwrap_or(0));
    let (x1, y1) = (
        on.iter().map(|s| s.x + s.size().0).max().unwrap_or(1),
        on.iter().map(|s| s.y + s.size().1).max().unwrap_or(1),
    );
    let off = d.draft.len() - on.len();
    let room = if off > 0 { 64.0 } else { 0.0 };
    let (dw, dh) = ((x1 - x0) as f64, (y1 - y0) as f64);
    // Leave space around, so there's somewhere to drag to.
    let scale = ((w - 120.0) / dw).min((h - 80.0 - room) / dh).min(0.1);
    let v = View {
        scale,
        x: (w - dw * scale) / 2.0 - x0 as f64 * scale,
        y: (h - room - dh * scale) / 2.0 - y0 as f64 * scale,
    };
    let mut parked = 0;
    let areas = d
        .draft
        .iter()
        .map(|t| match t.spot {
            Some(s) => {
                let (sw, sh) = s.size();
                (v.x + s.x as f64 * scale, v.y + s.y as f64 * scale, sw as f64 * scale, sh as f64 * scale)
            }
            None => {
                parked += 1;
                (w - 24.0 - parked as f64 * 100.0, h - 20.0 - 48.0, 88.0, 48.0)
            }
        })
        .collect();
    (v, areas)
}

struct Drag {
    screen: usize,
    view: View,
    areas: Vec<Area>,
    by: (f64, f64),
}

fn arrangement(app: &Rc<App>, d: &Data) -> gtk::Box {
    let canvas = gtk::DrawingArea::new();
    canvas.add_css_class("set-canvas");
    canvas.set_content_height(CANVAS_HEIGHT);
    canvas.set_hexpand(true);
    canvas.set_focusable(true);
    canvas.update_property(&[gtk::accessible::Property::Label("Arrangement of your screens")]);
    let drag: Rc<RefCell<Option<Drag>>> = Rc::default();

    let (data, dr) = (d.clone(), drag.clone());
    canvas.set_draw_func(move |_, c, w, h| draw(c, w as f64, h as f64, &data, dr.borrow().as_ref()));

    let g = gtk::GestureDrag::new();
    let (data, dr, weak) = (d.clone(), drag.clone(), canvas.downgrade());
    g.connect_drag_begin(move |g, x, y| {
        let Some(c) = weak.upgrade() else { return };
        c.grab_focus();
        let (view, areas) = arrange(&data, c.width() as f64, c.height() as f64);
        // The selected one first: duplicates lie on top of each other.
        let hit = std::iter::once(data.selected)
            .chain(0..areas.len())
            .filter(|&i| i < areas.len())
            .find(|&i| {
                let (ax, ay, aw, ah) = areas[i];
                x >= ax && y >= ay && x <= ax + aw && y <= ay + ah
            });
        match hit {
            Some(screen) => *dr.borrow_mut() = Some(Drag { screen, view, areas, by: (0.0, 0.0) }),
            None => {
                g.set_state(gtk::EventSequenceState::Denied);
            }
        }
    });
    let (data, dr, weak) = (d.clone(), drag.clone(), canvas.downgrade());
    g.connect_drag_update(move |_, x, y| {
        if let Some(d) = dr.borrow_mut().as_mut().filter(|d| data.draft[d.screen].spot.is_some()) {
            d.by = (x, y);
        }
        if let Some(c) = weak.upgrade() {
            c.queue_draw();
        }
    });
    let (dr, a) = (drag, Rc::downgrade(app));
    g.connect_drag_end(move |_, _, _| {
        let (Some(dg), Some(a)) = (dr.borrow_mut().take(), a.upgrade()) else { return };
        let moved = dg.by.0.abs() + dg.by.1.abs() > 4.0;
        edit(&a, |d| {
            d.selected = dg.screen;
            if moved {
                drop_at(d, dg.screen, dg.by, dg.view.scale);
            }
        });
    });
    canvas.add_controller(g);

    // Arrow keys move the selected screen to that side.
    let keys = gtk::EventControllerKey::new();
    let a = Rc::downgrade(app);
    keys.connect_key_pressed(move |_, key, _, _| {
        let far = 20_000.0;
        let by = match key {
            gdk::Key::Left => (-far, 0.0),
            gdk::Key::Right => (far, 0.0),
            gdk::Key::Up => (0.0, -far),
            gdk::Key::Down => (0.0, far),
            _ => return glib::Propagation::Proceed,
        };
        if let Some(a) = a.upgrade() {
            edit(&a, |d| drop_at(d, d.selected, by, 1.0));
        }
        glib::Propagation::Stop
    });
    canvas.add_controller(keys);

    let foot = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    foot.add_css_class("set-row");
    let hint = text(
        if d.setup.screens.len() > 1 { "Drag the screens to where they stand on your desk." } else { "One screen is connected." },
        "set-desc",
    );
    hint.set_hexpand(true);
    hint.set_valign(gtk::Align::Center);
    foot.append(&hint);
    let a = Rc::downgrade(app);
    foot.append(&button("IDENTIFY", "btn-outline", move || {
        if let Some(a) = a.upgrade() {
            a.tell_shell(&["displays", "identify"]);
        }
    }));
    section("ARRANGEMENT", &[canvas.upcast(), foot.upcast()])
}

/// Drop screen `i` after dragging it `by` canvas pixels.
fn drop_at(d: &mut Data, i: usize, by: (f64, f64), scale: f64) {
    let Some(s) = d.draft[i].spot else { return };
    let (x, y) = (s.x + (by.0 / scale) as i32, s.y + (by.1 / scale) as i32);
    let Some((nx, ny)) = layout::place(&d.draft, i, x, y) else { return };
    if let Some(s) = d.draft[i].spot.as_mut() {
        (s.x, s.y) = (nx, ny);
    }
    layout::tidy(&mut d.draft);
}

fn draw(c: &cairo::Context, w: f64, h: f64, d: &Data, drag: Option<&Drag>) {
    let p = State::load().theme.palette();
    let color = |hex: &str, a: f64| {
        let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
        c.set_source_rgba((v >> 16 & 255) as f64 / 255.0, (v >> 8 & 255) as f64 / 255.0, (v & 255) as f64 / 255.0, a);
    };
    let write = |s: &str, font: &str, size: f64, cx: f64, cy: f64| {
        c.select_font_face(font, cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        c.set_font_size(size);
        let Ok(e) = c.text_extents(s) else { return };
        c.move_to(cx - e.width() / 2.0 - e.x_bearing(), cy - e.height() / 2.0 - e.y_bearing());
        let _ = c.show_text(s);
        c.new_path();
    };
    let (view, mut areas) = match drag {
        Some(d) => (d.view, d.areas.clone()),
        None => arrange(d, w, h),
    };
    // Where the dragged one would land.
    if let Some(g) = drag.filter(|g| g.by != (0.0, 0.0)) {
        if let Some(s) = d.draft[g.screen].spot {
            let (x, y) = (s.x + (g.by.0 / view.scale) as i32, s.y + (g.by.1 / view.scale) as i32);
            if let Some((nx, ny)) = layout::place(&d.draft, g.screen, x, y) {
                let (_, _, aw, ah) = areas[g.screen];
                color(p.blue, 0.12);
                c.rectangle(view.x + nx as f64 * view.scale, view.y + ny as f64 * view.scale, aw, ah);
                let _ = c.fill_preserve();
                color(p.blue, 0.9);
                c.set_line_width(1.0);
                c.set_dash(&[4.0, 3.0], 0.0);
                let _ = c.stroke();
                c.set_dash(&[], 0.0);
            }
            areas[g.screen].0 += g.by.0;
            areas[g.screen].1 += g.by.1;
        }
    }
    let front = drag.map_or(d.selected, |g| g.screen);
    let order = (0..areas.len()).filter(|&i| i != front).chain((front < areas.len()).then_some(front));
    let dup = layout::in_use(&d.setup, &d.draft) == Some(Use::Duplicate);
    for i in order {
        let (ax, ay, aw, ah) = areas[i];
        let on = d.draft[i].spot.is_some();
        let (x, y, aw, ah) = (ax.round() + 0.5, ay.round() + 0.5, aw.round() - 1.0, ah.round() - 1.0);
        color(if on { p.surface } else { p.bg }, if drag.is_some_and(|g| g.screen == i) { 0.92 } else { 1.0 });
        c.rectangle(x, y, aw, ah);
        let _ = c.fill();
        let chosen = i == front;
        color(if chosen { p.text } else { p.line }, 1.0);
        c.set_line_width(if chosen { 2.0 } else { 1.0 });
        if !on {
            c.set_dash(&[4.0, 3.0], 0.0);
        }
        c.rectangle(x, y, aw, ah);
        let _ = c.stroke();
        c.set_dash(&[], 0.0);
        let (cx, cy) = (x + aw / 2.0, y + ah / 2.0);
        if !on {
            color(p.muted, 1.0);
            write(&d.numeral(i), "Noto Sans CJK JP", 16.0, cx, cy - 8.0);
            write("OFF", "JetBrains Mono", 9.0, cx, cy + 13.0);
            continue;
        }
        color(p.text, 1.0);
        if dup {
            let all: Vec<String> = (0..areas.len()).filter(|&j| d.draft[j].spot.is_some()).map(|j| d.numeral(j)).collect();
            write(&all.join("  "), "Noto Sans CJK JP", (ah * 0.26).clamp(14.0, 40.0), cx, cy);
        } else {
            let big = (ah * 0.3).clamp(14.0, 44.0);
            write(&d.numeral(i), "Noto Sans CJK JP", big, cx, cy - if ah > 90.0 { 12.0 } else { 0.0 });
            if ah > 90.0 && aw > 90.0 {
                color(p.muted, 1.0);
                write(&d.screen_name(&d.setup.screens[i]), "Inter", 12.0, cx, cy + big / 2.0 + 10.0);
            }
        }
        if d.draft[i].main {
            color(p.green, 1.0);
            c.rectangle(x + 8.0, y + 8.0, 8.0, 8.0);
            let _ = c.fill();
        }
    }
}

// ───────────────────────────── Use ─────────────────────────────

fn how(app: &Rc<App>, d: &Data) -> gtk::Box {
    let mut opts = choices(&[("extend", "EXTEND"), ("duplicate", "DUPLICATE")]);
    for i in 0..d.setup.screens.len() {
        opts.push((i.to_string(), format!("ONLY {}", d.numeral(i))));
    }
    let now = match layout::in_use(&d.setup, &d.draft) {
        Some(Use::Extend) => "extend".to_owned(),
        Some(Use::Duplicate) => "duplicate".to_owned(),
        Some(Use::Only(i)) => i.to_string(),
        None => String::new(),
    };
    let a = Rc::downgrade(app);
    let seg = segmented(&opts, &now, move |v| {
        let Some(a) = a.upgrade() else { return };
        edit(&a, |d| {
            let to = match v {
                "extend" => Use::Extend,
                "duplicate" => Use::Duplicate,
                i => Use::Only(i.parse().unwrap_or(0)),
            };
            d.draft = layout::reuse(&d.setup, &d.draft, &d.home, to);
            if let Use::Only(i) = to {
                d.selected = i;
            }
        });
    });
    seg.add_css_class("set-segmented-cjk");
    let limited = server::limited();
    seg.set_sensitive(!limited);
    let why = if limited { "Not while running on this graphics card: its driver can freeze." } else { "" };
    section("SEVERAL SCREENS", &[row("Use them to", why, &seg)])
}

// ───────────────────────────── The selected screen ─────────────────────────────

fn one(app: &Rc<App>, d: &Data) -> gtk::Box {
    let i = d.selected.min(d.setup.screens.len() - 1);
    let s = &d.setup.screens[i];
    let t = &d.draft[i];
    let mut rows = Vec::new();

    if d.setup.screens.len() > 1 {
        let opts: Vec<_> =
            (0..d.setup.screens.len()).map(|j| (j.to_string(), d.numeral(j))).collect();
        let a = Rc::downgrade(app);
        let pick = segmented(&opts, &i.to_string(), move |v| {
            if let Some(a) = a.upgrade() {
                edit(&a, |d| d.selected = v.parse().unwrap_or(0));
            }
        });
        pick.add_css_class("set-segmented-cjk");
        rows.push(row("Screen", "Or click it above.", &pick));
    }

    let custom = d.file.names.iter().any(|n| n.socket == s.socket && n.monitor.same(&s.monitor));
    let (a, connector) = (Rc::downgrade(app), s.connector.clone());
    let name = field(if custom { d.screen_name(s) } else { String::new() }.as_str(), &s.monitor.label(), move |v| {
        if let Some(a) = a.upgrade() {
            a.tell_shell(&["displays", "name", &connector, v.trim()]);
        }
        Ok(())
    });
    name.set_size_request(220, -1);
    name.set_hexpand(false);
    rows.push(row("Name", &format!("{} on {}", s.monitor.label(), s.connector), &name));

    let usable = s.best_mode().is_some();
    let others_on = d.draft.iter().enumerate().any(|(j, t)| j != i && t.spot.is_some());
    let a = Rc::downgrade(app);
    let onoff = segmented(
        &choices(&[("on", "ON"), ("off", "OFF")]),
        if t.spot.is_some() { "on" } else { "off" },
        move |v| {
            let Some(a) = a.upgrade() else { return };
            edit(&a, |d| {
                if v == "off" {
                    d.draft[i].spot = None;
                    layout::tidy(&mut d.draft);
                } else {
                    let only = Target { spot: None, main: false };
                    // Just this one comes back; the others stay as they are.
                    let back = layout::reuse(&d.setup, &d.draft, &d.home, Use::Extend);
                    let mut next = d.draft.clone();
                    next[i] = back.get(i).cloned().unwrap_or(only);
                    layout::tidy(&mut next);
                    d.draft = next;
                }
            });
        },
    );
    onoff.set_sensitive(usable && (others_on || t.spot.is_none()) && !server::limited());
    let why = match (usable, others_on) {
        _ if server::limited() => "Can't be changed while running on this graphics card.",
        (false, _) => "This screen reports nothing it can show.",
        (_, false) if t.spot.is_some() => "The only one that's on, so it stays on.",
        _ => "",
    };
    rows.push(row("Use this screen", why, &onoff));

    let Some(spot) = t.spot else { return section(&title(d, i), &rows) };

    if t.main {
        let l = mono("MAIN SCREEN");
        l.add_css_class("set-value");
        rows.push(row("Main screen", "Games and new windows start here.", &l));
    } else {
        let a = Rc::downgrade(app);
        let b = button("MAKE MAIN", "btn-outline", move || {
            if let Some(a) = a.upgrade() {
                edit(&a, |d| {
                    for (j, t) in d.draft.iter_mut().enumerate() {
                        t.main = j == i;
                    }
                });
            }
        });
        rows.push(row("Main screen", "Games and new windows start here.", &b));
    }

    let dup = layout::in_use(&d.setup, &d.draft) == Some(Use::Duplicate);
    // Resolutions, largest first.
    let mut sizes: Vec<(u32, u32)> = s.modes.iter().map(|m| (m.width, m.height)).collect();
    sizes.sort_by_key(|(w, h)| std::cmp::Reverse((w * h, *w)));
    sizes.dedup();
    let opts: Vec<_> = sizes
        .iter()
        .map(|&(w, h)| {
            let native = if s.native == Some((w, h)) { "  (native)" } else { "" };
            (format!("{w}x{h}"), format!("{w} × {h}{native}"))
        })
        .collect();
    let (a, modes) = (Rc::downgrade(app), s.modes.clone());
    let res = select(&opts, &format!("{}x{}", spot.mode.width, spot.mode.height), move |v| {
        let Some(a) = a.upgrade() else { return };
        let best = modes
            .iter()
            .copied()
            .filter(|m| format!("{}x{}", m.width, m.height) == v)
            .max_by_key(|m| m.mhz);
        if let Some(m) = best {
            edit(&a, |d| layout::resize(&mut d.draft, i, m, spot.rotation));
        }
    });
    res.set_sensitive(!dup);
    let why = if dup { "Duplicated screens share one resolution." } else { "" };
    rows.push(row("Resolution", why, &res));

    let mut rates: Vec<Mode> = s
        .modes
        .iter()
        .copied()
        .filter(|m| (m.width, m.height) == (spot.mode.width, spot.mode.height))
        .collect();
    rates.sort_by_key(|m| std::cmp::Reverse(m.mhz));
    let opts: Vec<_> = rates.iter().map(|m| (m.mhz.to_string(), format!("{} Hz", hz(m.hz())))).collect();
    let a = Rc::downgrade(app);
    let rate = select(&opts, &spot.mode.mhz.to_string(), move |v| {
        let (Some(a), Ok(mhz)) = (a.upgrade(), v.parse()) else { return };
        edit(&a, |d| layout::resize(&mut d.draft, i, Mode { mhz, ..spot.mode }, spot.rotation));
    });
    rows.push(row("Refresh rate", "", &rate));

    let a = Rc::downgrade(app);
    let rot = segmented(
        &choices(&[("normal", "NORMAL"), ("left", "LEFT"), ("right", "RIGHT"), ("inverted", "FLIPPED")]),
        spot.rotation.arg(),
        move |v| {
            let Some(a) = a.upgrade() else { return };
            let r = match v {
                "left" => Rotation::Left,
                "right" => Rotation::Right,
                "inverted" => Rotation::Inverted,
                _ => Rotation::Normal,
            };
            edit(&a, |d| layout::resize(&mut d.draft, i, spot.mode, r));
        },
    );
    rot.set_sensitive(!dup && !server::limited());
    let why = if server::limited() { "Not on this graphics card: its driver can't turn a screen back." } else { "" };
    rows.push(row("Rotation", why, &rot));
    section(&title(d, i), &rows)
}

fn title(d: &Data, i: usize) -> String {
    d.screen_name(&d.setup.screens[i]).to_uppercase()
}

// ───────────────────────────── Live switching ─────────────────────────────

fn live(app: &Rc<App>, d: &Data) -> gtk::Box {
    let a = Rc::downgrade(app);
    let sw = toggle(d.file.live, move |on| {
        if let Some(a) = a.upgrade() {
            a.tell_shell(&["displays", "live", if on { "on" } else { "off" }]);
        }
    });
    section(
        "EXPERIMENTAL",
        &[row(
            "Live switching",
            "Apply changes right away. This has crashed the NVIDIA driver before: save your work first. Off, nothing on your screens is changed.",
            &sw,
        )],
    )
}

// ───────────────────────────── Profiles ─────────────────────────────

fn saved(app: &Rc<App>, d: &Data) -> gtk::Box {
    let mut rows = Vec::new();
    let a = Rc::downgrade(app);
    let auto = toggle(d.file.automatic, move |on| {
        if let Some(a) = a.upgrade() {
            a.tell_shell(&["displays", "automatic", if on { "on" } else { "off" }]);
        }
    });
    rows.push(row(
        "Automatic",
        if server::limited() {
            "When a screen drops out, its workspaces move to the main one, and back when it returns. The screens themselves are left alone on this graphics card."
        } else {
            "When screens are plugged in or out, use the profile that fits. Workspaces of a missing screen move to the main one, and back when it returns."
        },
        &auto,
    ));
    let fits = |p: &Profile| p.matches(&d.setup.screens).is_some();
    let mut list: Vec<&Profile> = d.file.profiles.iter().collect();
    list.sort_by_key(|p| (!fits(p), std::cmp::Reverse(p.last_used)));
    for p in list {
        let used = d.in_use && p.name == d.name;
        let state = if used {
            "In use".to_owned()
        } else if fits(p) {
            "For the screens connected now".to_owned()
        } else {
            let names: Vec<String> = p.screens.iter().map(|s| s.monitor.label()).collect();
            format!("For {}", names.join(" + "))
        };
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("status-dot");
        if !used {
            dot.add_css_class("none");
        }
        dot.set_valign(gtk::Align::Center);
        line.append(&dot);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 4);
        col.set_hexpand(true);
        let (a, old) = (Rc::downgrade(app), p.name.clone());
        let taken: Vec<String> = d.file.profiles.iter().map(|q| q.name.clone()).filter(|n| *n != p.name).collect();
        let name = field(&p.name, "Profile name", move |v| {
            let v = v.trim();
            if v.is_empty() {
                return Err("A profile needs a name.".into());
            }
            if taken.iter().any(|t| t == v) {
                return Err("There's already one called that.".into());
            }
            if let Some(a) = a.upgrade() {
                a.tell_shell(&["displays", "rename", &old, v]);
            }
            Ok(())
        });
        name.set_margin_start(8);
        col.append(&name);
        let l = text(&state, "set-desc");
        l.set_margin_start(8);
        col.append(&l);
        line.append(&col);
        if fits(p) && !used {
            let (a, p) = (Rc::downgrade(app), p.clone());
            let b = button("USE", "btn-outline", move || {
                if let Some(a) = a.upgrade() {
                    attempt(&a, &p);
                }
            });
            b.set_valign(gtk::Align::Start);
            line.append(&b);
        }
        if !used {
            let (a, name) = (Rc::downgrade(app), p.name.clone());
            line.append(&icon_button("\u{f00d}", &format!("Delete {}", p.name), move || {
                if let Some(a) = a.upgrade() {
                    a.tell_shell(&["displays", "delete", &name]);
                }
            }));
        }
        let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
        b.add_css_class("set-row");
        b.append(&line);
        rows.push(b.upcast());
    }
    let a = Rc::downgrade(app);
    let add = field("", "name, then Enter", move |v| {
        let Some(a) = a.upgrade() else { return Ok(()) };
        if !v.trim().is_empty() {
            a.tell_shell(&["displays", "save", v.trim()]);
        }
        Ok(())
    });
    add.set_halign(gtk::Align::Start);
    add.set_size_request(260, -1);
    rows.push(wide_row("Save the current layout as a profile", "Each set of screens can have several.", &add));
    section("PROFILES", &rows)
}
