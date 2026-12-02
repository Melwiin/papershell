//! Wallpaper picker: a slim strip across the active monitor.
//!
//!   WALLPAPER 11  [ALL|LIGHT|DARK]   paper-cat-on-white-chair · 3840×2880   [THIS SCREEN|BOTH]  [SET]
//!   ▢ ▢ ▣ ▢ ▢ ▢ ▢ ▢ ▢ …   (each thumbnail tagged LIGHT 84 / DARK 12)
//!
//! ←/→ (or h/l, or the mouse wheel) browse with live preview · Enter sets ·
//! Esc goes back · Tab cycles the filter · T toggles this screen / both.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, glib, pango, prelude::*};

use crate::bar::BAR_HEIGHT;
use crate::wallpaper::Entry;
use crate::x11::{self, Rect};

const MARGIN: i32 = 24;
const THUMB_W: i32 = 192;
const THUMB_H: i32 = 108;
const PREVIEW_DELAY: Duration = Duration::from_millis(140);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Screen,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Light,
    Dark,
}

impl Filter {
    fn admits(self, e: &Entry) -> bool {
        match self {
            Filter::All => true,
            Filter::Light => !e.is_dark(),
            Filter::Dark => e.is_dark(),
        }
    }
    fn next(self) -> Self {
        match self {
            Filter::All => Filter::Light,
            Filter::Light => Filter::Dark,
            Filter::Dark => Filter::All,
        }
    }
}

pub struct Callbacks {
    pub preview: Box<dyn Fn(&Path, Target)>,
    pub commit: Box<dyn Fn(&Path, Target)>,
    pub cancel: Box<dyn Fn()>,
}

struct Item {
    button: gtk::Button,
    current: gtk::Box,
}

pub struct Picker {
    window: gtk::Window,
    frame: gtk::Box,
    scroller: gtk::ScrolledWindow,
    strip: gtk::Box,
    count: gtk::Label,
    title: gtk::Label,
    meta: gtk::Label,
    filters: Vec<(Filter, gtk::Button)>,
    targets: Vec<(Target, gtk::Button)>,
    entries: RefCell<Vec<Entry>>,
    items: RefCell<Vec<Item>>,
    selected: Cell<Option<usize>>,
    current: RefCell<Option<PathBuf>>,
    filter: Cell<Filter>,
    target: Cell<Target>,
    live: Cell<bool>,
    pos: Cell<(i32, i32)>,
    preview_timer: RefCell<Option<glib::SourceId>>,
    cb: Callbacks,
}

fn mono(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("label-mono");
    l
}

fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

fn seg_button(text: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(&mono(text)));
    b.add_css_class("seg");
    b.set_cursor_from_name(Some("pointer"));
    b
}

impl Picker {
    pub fn new(app: &gtk::Application, cb: Callbacks) -> Rc<Self> {
        let window = gtk::Window::builder()
            .application(app)
            .title("papershell wallpaper")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("papershell");
        window.add_css_class("picker");

        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("picker-frame");

        // ── Header ──
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 16);
        head.add_css_class("picker-head");
        let t = mono("WALLPAPER");
        t.add_css_class("section-title");
        let count = mono("0");
        count.add_css_class("section-title");
        head.append(&t);
        head.append(&count);

        let fseg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        fseg.add_css_class("segmented");
        fseg.set_valign(gtk::Align::Center);
        let filters: Vec<(Filter, gtk::Button)> = [(Filter::All, "ALL"), (Filter::Light, "LIGHT"), (Filter::Dark, "DARK")]
            .into_iter()
            .map(|(f, s)| {
                let b = seg_button(s);
                fseg.append(&b);
                (f, b)
            })
            .collect();
        head.append(&fseg);

        let info = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        info.set_hexpand(true);
        info.set_halign(gtk::Align::Center);
        let title = gtk::Label::new(None);
        title.add_css_class("picker-title");
        title.set_ellipsize(pango::EllipsizeMode::End);
        let meta = mono("");
        meta.add_css_class("section-title");
        info.append(&title);
        info.append(&meta);
        head.append(&info);

        let tseg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        tseg.add_css_class("segmented");
        tseg.set_valign(gtk::Align::Center);
        let targets: Vec<(Target, gtk::Button)> = [(Target::Screen, "THIS SCREEN"), (Target::Both, "BOTH")]
            .into_iter()
            .map(|(t, s)| {
                let b = seg_button(s);
                tseg.append(&b);
                (t, b)
            })
            .collect();
        head.append(&tseg);

        let set = gtk::Button::new();
        set.set_child(Some(&mono("SET")));
        set.add_css_class("btn-solid");
        set.set_cursor_from_name(Some("pointer"));
        set.set_valign(gtk::Align::Center);
        head.append(&set);

        let hint = mono("← → BROWSE · ↵ SET · ESC");
        hint.add_css_class("section-title");
        head.append(&hint);
        frame.append(&head);

        // ── Strip ──
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        strip.add_css_class("picker-strip");
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&strip)
            .build();
        frame.append(&scroller);
        window.set_child(Some(&frame));

        let picker = Rc::new(Picker {
            window,
            frame,
            scroller,
            strip,
            count,
            title,
            meta,
            filters,
            targets,
            entries: RefCell::default(),
            items: RefCell::default(),
            selected: Cell::new(None),
            current: RefCell::new(None),
            filter: Cell::new(Filter::All),
            target: Cell::new(Target::Screen),
            live: Cell::new(true),
            pos: Cell::new((0, 0)),
            preview_timer: RefCell::default(),
            cb,
        });

        // Override-redirect + placement before the first map.
        let weak = Rc::downgrade(&picker);
        picker.window.connect_realize(move |w| {
            let (Some(p), Some(id)) = (weak.upgrade(), x11::xid(w)) else { return };
            let (x, y) = p.pos.get();
            if let Err(e) = x11::make_popup(id, x, y) {
                eprintln!("papershell: picker setup failed: {e}");
            }
        });

        for (f, b) in &picker.filters {
            let (f, weak) = (*f, Rc::downgrade(&picker));
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.set_filter(f);
                }
            });
        }
        for (t, b) in &picker.targets {
            let (t, weak) = (*t, Rc::downgrade(&picker));
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.set_target(t);
                }
            });
        }
        let weak = Rc::downgrade(&picker);
        set.connect_clicked(move |_| {
            if let Some(p) = weak.upgrade() {
                p.commit();
            }
        });

        // Keyboard (capture phase, so buttons don't swallow the arrows).
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&picker);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            use gdk::Key;
            match key {
                Key::Left | Key::h | Key::KP_Left => p.step(-1),
                Key::Right | Key::l | Key::KP_Right => p.step(1),
                Key::Home => p.select_visible(0),
                Key::End => p.select_visible(usize::MAX),
                Key::Return | Key::KP_Enter | Key::space => p.commit(),
                Key::Escape => p.cancel(),
                Key::Tab | Key::ISO_Left_Tab => p.set_filter(p.filter.get().next()),
                Key::t | Key::T => p.set_target(match p.target.get() {
                    Target::Screen => Target::Both,
                    Target::Both => Target::Screen,
                }),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        picker.window.add_controller(keys);

        // Mouse wheel browses.
        let scroll = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(&picker);
        scroll.connect_scroll(move |_, dx, dy| {
            if let Some(p) = weak.upgrade() {
                let d = if dy != 0.0 { dy } else { dx };
                p.step(if d > 0.0 { 1 } else { -1 });
            }
            glib::Propagation::Stop
        });
        picker.scroller.add_controller(scroll);

        picker.sync_segments();
        picker
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    /// Replace the list (keeps the selection on the same file when possible).
    pub fn set_entries(self: &Rc<Self>, entries: Vec<Entry>) {
        if *self.entries.borrow() == entries {
            return;
        }
        let keep = self.selected_entry().map(|e| e.path);
        while let Some(c) = self.strip.first_child() {
            self.strip.remove(&c);
        }
        let mut items = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            let item = Self::build_item(e);
            let weak = Rc::downgrade(self);
            item.button.connect_clicked(move |_| {
                let Some(p) = weak.upgrade() else { return };
                if p.selected.get() == Some(i) {
                    p.commit();
                } else {
                    p.select(i);
                }
            });
            self.strip.append(&item.button);
            items.push(item);
        }
        *self.entries.borrow_mut() = entries;
        *self.items.borrow_mut() = items;
        self.selected.set(None);
        self.apply_filter();
        self.mark_current();
        let idx = keep
            .and_then(|k| self.entries.borrow().iter().position(|e| e.path == k))
            .or_else(|| self.current_index());
        match idx {
            Some(i) => self.select_quiet(i),
            None => self.select_visible_quiet(0),
        }
    }

    fn build_item(e: &Entry) -> Item {
        let button = gtk::Button::new();
        button.add_css_class("wp-item");
        button.set_cursor_from_name(Some("pointer"));
        button.set_tooltip_text(Some(&e.name));

        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let overlay = gtk::Overlay::new();
        let pic = gtk::Picture::for_filename(&e.thumb);
        pic.set_content_fit(gtk::ContentFit::Cover);
        pic.set_can_shrink(true);
        pic.set_size_request(THUMB_W, THUMB_H);
        pic.add_css_class("wp-thumb");
        overlay.set_child(Some(&pic));
        let current = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        current.add_css_class("wp-current");
        current.set_halign(gtk::Align::Start);
        current.set_valign(gtk::Align::Start);
        current.set_visible(false);
        overlay.add_overlay(&current);
        col.append(&overlay);

        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let name = mono(&e.name.to_uppercase());
        name.add_css_class("wp-name");
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(pango::EllipsizeMode::End);
        name.set_max_width_chars(1);
        let tag = mono(&format!("{} {}", if e.is_dark() { "DARK" } else { "LIGHT" }, e.lightness));
        tag.add_css_class("wp-tag");
        tag.add_css_class(if e.is_dark() { "dark" } else { "light" });
        row.append(&name);
        row.append(&tag);
        col.append(&row);

        button.set_child(Some(&col));
        Item { button, current }
    }

    fn selected_entry(&self) -> Option<Entry> {
        self.selected.get().and_then(|i| self.entries.borrow().get(i).cloned())
    }

    fn current_index(&self) -> Option<usize> {
        let cur = self.current.borrow();
        let cur = cur.as_ref()?;
        self.entries.borrow().iter().position(|e| &e.path == cur)
    }

    fn mark_current(&self) {
        let cur = self.current_index();
        for (i, it) in self.items.borrow().iter().enumerate() {
            it.current.set_visible(Some(i) == cur);
        }
    }

    fn visible(&self) -> Vec<usize> {
        let f = self.filter.get();
        self.entries.borrow().iter().enumerate().filter(|(_, e)| f.admits(e)).map(|(i, _)| i).collect()
    }

    fn apply_filter(&self) {
        let f = self.filter.get();
        let entries = self.entries.borrow();
        for (it, e) in self.items.borrow().iter().zip(entries.iter()) {
            it.button.set_visible(f.admits(e));
        }
        self.count.set_text(&self.visible().len().to_string());
    }

    fn sync_segments(&self) {
        for (f, b) in &self.filters {
            set_class(b, "selected", *f == self.filter.get());
        }
        for (t, b) in &self.targets {
            set_class(b, "selected", *t == self.target.get());
        }
    }

    fn set_filter(self: &Rc<Self>, f: Filter) {
        self.filter.set(f);
        self.sync_segments();
        self.apply_filter();
        let vis = self.visible();
        if !self.selected.get().is_some_and(|s| vis.contains(&s)) {
            self.select_visible(0);
        }
    }

    fn set_target(self: &Rc<Self>, t: Target) {
        self.target.set(t);
        self.sync_segments();
        self.schedule_preview();
    }

    /// Select without previewing (used when (re)opening).
    fn select_quiet(self: &Rc<Self>, i: usize) {
        let items = self.items.borrow();
        for (j, it) in items.iter().enumerate() {
            set_class(&it.button, "selected", j == i);
        }
        drop(items);
        self.selected.set(Some(i));
        if let Some(e) = self.selected_entry() {
            self.title.set_text(&e.name);
            self.meta.set_text(&format!(
                "{}×{} · {} {}",
                e.width,
                e.height,
                if e.is_dark() { "DARK" } else { "LIGHT" },
                e.lightness
            ));
        }
        self.scroll_to_selected();
    }

    fn select(self: &Rc<Self>, i: usize) {
        self.select_quiet(i);
        self.schedule_preview();
    }

    fn select_visible_quiet(self: &Rc<Self>, n: usize) {
        let vis = self.visible();
        if let Some(&i) = vis.get(n.min(vis.len().saturating_sub(1))) {
            self.select_quiet(i);
        } else {
            self.selected.set(None);
            self.title.set_text("No wallpapers here yet");
            self.meta.set_text("");
        }
    }

    fn select_visible(self: &Rc<Self>, n: usize) {
        self.select_visible_quiet(n);
        self.schedule_preview();
    }

    fn step(self: &Rc<Self>, delta: i32) {
        let vis = self.visible();
        if vis.is_empty() {
            return;
        }
        let pos = self.selected.get().and_then(|s| vis.iter().position(|&v| v == s)).unwrap_or(0) as i32;
        let next = (pos + delta).rem_euclid(vis.len() as i32) as usize;
        self.select(vis[next]);
    }

    fn scroll_to_selected(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        // Allocation may not be ready yet (just opened / just rebuilt).
        glib::idle_add_local_once(move || {
            let Some(p) = weak.upgrade() else { return };
            let Some(i) = p.selected.get() else { return };
            let items = p.items.borrow();
            let Some(it) = items.get(i) else { return };
            let Some(b) = it.button.compute_bounds(&p.strip) else { return };
            let adj = p.scroller.hadjustment();
            let target = b.x() as f64 + b.width() as f64 / 2.0 - adj.page_size() / 2.0;
            adj.set_value(target.clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower())));
        });
    }

    fn schedule_preview(self: &Rc<Self>) {
        if !self.live.get() || !self.is_open() {
            return;
        }
        if let Some(id) = self.preview_timer.borrow_mut().take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(PREVIEW_DELAY, move || {
            let Some(p) = weak.upgrade() else { return };
            p.preview_timer.borrow_mut().take();
            if let Some(e) = p.selected_entry() {
                (p.cb.preview)(&e.path, p.target.get());
            }
        });
        *self.preview_timer.borrow_mut() = Some(id);
    }

    fn stop_preview_timer(&self) {
        if let Some(id) = self.preview_timer.borrow_mut().take() {
            id.remove();
        }
    }

    /// Open on the monitor `mon` (full geometry). `current` = wallpaper set there now.
    pub fn show(self: &Rc<Self>, mon: Rect, position: &str, current: Option<PathBuf>, live: bool) {
        self.live.set(live);
        *self.current.borrow_mut() = current;
        self.mark_current();
        if let Some(i) = self.current_index() {
            self.select_quiet(i);
        } else if self.selected.get().is_none() {
            self.select_visible_quiet(0);
        }

        let width = mon.w as i32 - 2 * MARGIN;
        self.frame.set_size_request(width, -1);
        let (_, height, _, _) = self.frame.measure(gtk::Orientation::Vertical, width);
        let x = mon.x + MARGIN;
        let y = match position {
            "bottom" => mon.y + mon.h as i32 - height - MARGIN,
            "center" => mon.y + (mon.h as i32 - height) / 2,
            _ => mon.y + BAR_HEIGHT + MARGIN / 2,
        };
        self.pos.set((x, y));
        if let Some(id) = x11::xid(&self.window) {
            let _ = x11::move_xy(id, x, y);
        }
        self.window.present();

        // Place again after map and take the keyboard (the WM won't give it to us).
        let weak = Rc::downgrade(self);
        for delay in [30u64, 150] {
            let weak = weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(p) = weak.upgrade() else { return };
                if !p.is_open() {
                    return;
                }
                if let Some(id) = x11::xid(&p.window) {
                    let (x, y) = p.pos.get();
                    let _ = x11::move_xy(id, x, y);
                    if let Err(e) = x11::focus(id) {
                        if delay > 100 {
                            eprintln!("papershell: picker focus: {e}");
                        }
                    }
                }
            });
        }
        self.scroll_to_selected();
    }

    fn close(&self) {
        self.stop_preview_timer();
        self.window.set_visible(false);
    }

    /// Keep the selected picture.
    pub fn commit(self: &Rc<Self>) {
        let Some(e) = self.selected_entry() else { return };
        self.close();
        *self.current.borrow_mut() = Some(e.path.clone());
        self.mark_current();
        (self.cb.commit)(&e.path, self.target.get());
    }

    /// Close and restore what was set before.
    pub fn cancel(&self) {
        if !self.is_open() {
            return;
        }
        self.close();
        (self.cb.cancel)();
    }
}
