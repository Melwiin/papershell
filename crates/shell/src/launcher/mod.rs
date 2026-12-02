//! The launcher (Super+Space): Spotlight/Raycast-style command bar.
//!
//!   ┌──────────────────────────────────────────────────────────────┐
//!   │   Search apps, windows, files, commands…                      │
//!   ├──────────────────────────────────────────────────────────────┤
//!   │ APPLICATIONS                                │ preview (files) │
//!   │ ▢ Firefox          Web Browser          APP │                 │
//!   │ COMMANDS                                    │                 │
//!   │ ▢ Ink theme        Switch to dark   COMMAND │                 │
//!   ├──────────────────────────────────────────────────────────────┤
//!   │ APPLICATION              ↵ OPEN · CTRL K ACTIONS · ESC        │
//!   └──────────────────────────────────────────────────────────────┘
//!
//! ↑/↓ select · Enter runs · Ctrl+Enter runs the second action · Ctrl+K lists all
//! actions · Esc clears, goes back, closes.

pub mod calc;
pub mod model;
pub mod rank;
pub mod sources;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, pango, prelude::*};

use crate::config;
use crate::util::{home, log_slow, run};
use crate::x11::{self, Rect};
use model::{Action, Icon, Item, Run, Section, ShellCmd};
use rank::{Frecency, Fuzzy};

const WIDTH: i32 = 860;
const PREVIEW_WIDTH: i32 = 300;
const MAX_LIST_HEIGHT: i32 = 460;
const INDEX_MAX_AGE: Duration = Duration::from_secs(600);
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);

pub struct Callbacks {
    /// Current papershell commands (theme, audio, power, …).
    pub commands: Box<dyn Fn() -> Vec<Item>>,
    /// Run a command only the shell can perform.
    pub shell: Box<dyn Fn(ShellCmd)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Results,
    Actions,
}

pub struct Launcher {
    window: gtk::Window,
    frame: gtk::Box,
    entry: gtk::Entry,
    scroller: gtk::ScrolledWindow,
    list: gtk::Box,
    preview: gtk::Box,
    foot_left: gtk::Label,
    foot_right: gtk::Label,

    pool: RefCell<Vec<Item>>,
    recent: RefCell<Vec<PathBuf>>,
    file_index: RefCell<Arc<Vec<PathBuf>>>,
    index_built: Cell<Option<Instant>>,
    indexing: Cell<bool>,
    file_hits: RefCell<(String, Vec<Item>)>,
    file_gen: Cell<u64>,

    results: RefCell<Vec<Item>>,
    rows: RefCell<Vec<gtk::Box>>,
    selected: Cell<usize>,
    action_sel: Cell<usize>,
    mode: Cell<Mode>,
    armed: RefCell<Option<(String, glib::SourceId)>>,

    frecency: RefCell<Frecency>,
    config: RefCell<config::Launcher>,
    pos: Cell<(i32, i32)>,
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

fn icon_tile(icon: &Icon) -> gtk::Box {
    icon_tile_sized(icon, 20)
}

fn icon_tile_sized(icon: &Icon, px: i32) -> gtk::Box {
    let tile = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tile.add_css_class("icon-tile");
    tile.set_valign(gtk::Align::Center);
    tile.set_halign(gtk::Align::Start);
    tile.set_hexpand(false);
    let w: gtk::Widget = match icon {
        Icon::Gio(g) => {
            let img = gtk::Image::from_gicon(g);
            img.set_pixel_size(px);
            img.upcast()
        }
        Icon::Glyph(s) => {
            let l = gtk::Label::new(Some(s));
            l.add_css_class("icon");
            l.upcast()
        }
    };
    w.set_halign(gtk::Align::Center);
    w.set_valign(gtk::Align::Center);
    tile.set_homogeneous(true);
    tile.append(&w);
    tile
}

fn human_size(n: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 { format!("{n} B") } else { format!("{v:.1} {}", units[i]) }
}

impl Launcher {
    pub fn new(app: &gtk::Application, cb: Callbacks) -> Rc<Self> {
        let window = gtk::Window::builder()
            .application(app)
            .title("papershell launcher")
            .decorated(false)
            .resizable(false)
            .build();
        window.add_css_class("papershell");
        window.add_css_class("launcher");

        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("launcher-frame");
        frame.set_size_request(WIDTH, -1);

        // Search row
        let search = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        search.add_css_class("launcher-search");
        let glass = gtk::Label::new(Some(sources::G_SEARCH));
        glass.add_css_class("icon");
        glass.add_css_class("muted-label");
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Search apps, windows, files, commands…"));
        entry.set_hexpand(true);
        entry.add_css_class("launcher-entry");
        search.append(&glass);
        search.append(&entry);
        frame.append(&search);

        // Results + preview
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.add_css_class("launcher-body");
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("launcher-list");
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(MAX_LIST_HEIGHT)
            .hexpand(true)
            .child(&list)
            .build();
        let preview = gtk::Box::new(gtk::Orientation::Vertical, 12);
        preview.add_css_class("launcher-preview");
        preview.set_size_request(PREVIEW_WIDTH, -1);
        preview.set_visible(false);
        body.append(&scroller);
        body.append(&preview);
        frame.append(&body);

        // Footer
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        foot.add_css_class("launcher-foot");
        let foot_left = mono("");
        foot_left.add_css_class("section-title");
        foot_left.set_hexpand(true);
        foot_left.set_xalign(0.0);
        let foot_right = mono("");
        foot_right.add_css_class("section-title");
        foot.append(&foot_left);
        foot.append(&foot_right);
        frame.append(&foot);

        window.set_child(Some(&frame.clone()));

        let l = Rc::new(Launcher {
            window,
            frame,
            entry,
            scroller,
            list,
            preview,
            foot_left,
            foot_right,
            pool: RefCell::default(),
            recent: RefCell::default(),
            file_index: RefCell::new(Arc::new(Vec::new())),
            index_built: Cell::new(None),
            indexing: Cell::new(false),
            file_hits: RefCell::default(),
            file_gen: Cell::new(0),
            results: RefCell::default(),
            rows: RefCell::default(),
            selected: Cell::new(0),
            action_sel: Cell::new(0),
            mode: Cell::new(Mode::Results),
            armed: RefCell::new(None),
            frecency: RefCell::new(Frecency::load()),
            config: RefCell::new(config::Launcher::default()),
            pos: Cell::new((0, 0)),
            cb,
        });

        // Override-redirect + placement before the first map.
        let weak = Rc::downgrade(&l);
        l.window.connect_realize(move |w| {
            let (Some(l), Some(id)) = (weak.upgrade(), x11::xid(w)) else { return };
            let (x, y) = l.pos.get();
            if let Err(e) = x11::make_popup(id, x, y) {
                eprintln!("papershell: launcher setup failed: {e}");
            }
        });

        let weak = Rc::downgrade(&l);
        l.entry.connect_changed(move |_| {
            if let Some(l) = weak.upgrade() {
                l.disarm();
                l.mode.set(Mode::Results);
                l.refresh(true);
            }
        });

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&l);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(l) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
            use gdk::Key;
            match key {
                Key::Escape => l.escape(),
                Key::Down => l.step(1),
                Key::Up => l.step(-1),
                Key::n | Key::j if ctrl => l.step(1),
                Key::p if ctrl => l.step(-1),
                Key::k if ctrl => l.toggle_actions(),
                Key::Return | Key::KP_Enter => l.enter(ctrl),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        l.window.add_controller(keys);
        x11::hold_focus(&l.window);
        l
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    // ───────────── Opening / closing ─────────────

    pub fn show(self: &Rc<Self>, mon: Rect, cfg: config::Launcher) {
        let t_show = Instant::now();
        let ignore_changed = self.config.borrow().file_ignore != cfg.file_ignore;
        *self.config.borrow_mut() = cfg;
        self.mode.set(Mode::Results);
        self.disarm();
        self.entry.set_text("");
        let t = Instant::now();
        self.load_sources();
        log_slow("launcher load_sources", t, "");
        if ignore_changed {
            self.index_built.set(None);
        }
        self.ensure_index();
        self.refresh(true);

        let x = mon.x + (mon.w as i32 - WIDTH) / 2;
        let y = mon.y + (mon.h as f64 * 0.18) as i32;
        self.pos.set((x, y));
        if let Some(id) = x11::xid(&self.window) {
            let _ = x11::move_xy(id, x, y);
        }
        self.window.present();
        self.entry.grab_focus_without_selecting();
        log_slow("launcher show", t_show, "");

        let weak = Rc::downgrade(self);
        for delay in [30u64, 150] {
            let weak = weak.clone();
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(l) = weak.upgrade() else { return };
                if !l.is_open() {
                    return;
                }
                if let Some(id) = x11::xid(&l.window) {
                    let (x, y) = l.pos.get();
                    let _ = x11::move_xy(id, x, y);
                    if let Err(e) = x11::focus(id) {
                        if delay > 100 {
                            eprintln!("papershell: launcher focus: {e}");
                        }
                    }
                }
                if !l.entry.has_focus() {
                    l.entry.grab_focus_without_selecting();
                }
            });
        }
    }

    pub fn hide(&self) {
        if !self.is_open() {
            return;
        }
        self.disarm();
        self.window.set_visible(false);
    }

    pub fn toggle(self: &Rc<Self>, mon: Rect, cfg: config::Launcher) {
        if self.is_open() {
            self.hide();
        } else {
            self.show(mon, cfg);
        }
    }

    // ───────────── Sources ─────────────

    fn load_sources(self: &Rc<Self>) {
        let apps = sources::apps();
        let icons = Rc::new(sources::icon_index(&apps));
        let mut pool: Vec<Item> = apps.iter().map(sources::app_item).collect();
        pool.extend((self.cb.commands)());
        *self.pool.borrow_mut() = pool;
        *self.recent.borrow_mut() = sources::recent_files(20);

        // Windows: read in the background, then merge in.
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(wins) = gio::spawn_blocking(sources::windows).await else { return };
            let Some(l) = weak.upgrade() else { return };
            let items: Vec<Item> = wins.iter().map(|w| sources::window_item(w, &icons)).collect();
            l.pool.borrow_mut().extend(items);
            if l.is_open() {
                l.refresh(false);
            }
        });
    }

    /// (Re)build the home-folder index in the background when it's stale.
    pub fn ensure_index(self: &Rc<Self>) {
        let fresh = self.index_built.get().is_some_and(|t| t.elapsed() < INDEX_MAX_AGE);
        if fresh || self.indexing.replace(true) {
            return;
        }
        let ignore = self.config.borrow().file_ignore.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let root = home();
            let res = gio::spawn_blocking(move || sources::index_files(&root, &ignore)).await;
            let Some(l) = weak.upgrade() else { return };
            l.indexing.set(false);
            if let Ok(paths) = res {
                *l.file_index.borrow_mut() = Arc::new(paths);
                l.index_built.set(Some(Instant::now()));
                l.file_hits.borrow_mut().0.clear();
                if l.is_open() {
                    l.refresh(false);
                }
            }
        });
    }

    fn search_files_async(self: &Rc<Self>, query: String) {
        let my_gen = self.file_gen.get() + 1;
        self.file_gen.set(my_gen);
        let index = self.file_index.borrow().clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let q = query.clone();
            let n = index.len();
            let res = gio::spawn_blocking(move || {
                let t = Instant::now();
                let r = sources::search_files(&index, &q, 6);
                let ms = t.elapsed().as_millis();
                if ms > 30 {
                    eprintln!("papershell: slow file search (background): {ms} ms over {n} paths");
                }
                r
            })
            .await;
            let Some(l) = weak.upgrade() else { return };
            if l.file_gen.get() != my_gen {
                return; // a newer search is on its way
            }
            if let Ok(hits) = res {
                let items = hits.iter().map(|(_, p)| sources::file_item(Section::Files, p)).collect();
                *l.file_hits.borrow_mut() = (query, items);
                l.refresh(false);
            }
        });
    }

    // ───────────── Results ─────────────

    fn compute(self: &Rc<Self>, query: &str) -> Vec<Item> {
        let mut out: Vec<Item> = Vec::new();
        let fre = self.frecency.borrow();
        let pool = self.pool.borrow();

        if query.is_empty() {
            // Suggestions: what you use most, then recent files.
            let by_key: HashMap<&str, &Item> = pool.iter().map(|i| (i.key.as_str(), i)).collect();
            for key in fre.top(12) {
                if out.len() >= 6 {
                    break;
                }
                let item = if let Some(p) = key.strip_prefix("file:") {
                    let p = PathBuf::from(p);
                    p.exists().then(|| sources::file_item(Section::Suggestions, &p))
                } else {
                    by_key.get(key.as_str()).map(|i| (*i).clone())
                };
                if let Some(mut it) = item {
                    it.section = Section::Suggestions;
                    out.push(it);
                }
            }
            if out.is_empty() {
                out.extend(pool.iter().filter(|i| i.section == Section::Applications).take(6).cloned());
            }
            let shown: Vec<String> = out.iter().map(|i| i.key.clone()).collect();
            out.extend(
                self.recent
                    .borrow()
                    .iter()
                    .map(|p| sources::file_item(Section::RecentFiles, p))
                    .filter(|i| !shown.contains(&i.key))
                    .take(4),
            );
            return out;
        }

        // Calculator first.
        if let Some((result, what)) = calc::evaluate(query) {
            out.push(
                Item::new(Section::Calculator, &result, "calc", Icon::Glyph(sources::G_CALC))
                    .subtitle(what)
                    .accessory("COPY")
                    .action(Action::new("Copy result", Run::Copy(result.clone())))
                    .action(Action::new("Copy calculation", Run::Copy(format!("{query} = {result}")))),
            );
        }

        let (web_prefix, web_fallback) = sources::web(query, &self.config.borrow().web);
        if let Some(w) = web_prefix {
            out.push(w);
        }

        // Fuzzy over apps, windows and commands, boosted by what you use.
        let mut f = Fuzzy::new(query);
        let mut scored: Vec<Item> = pool
            .iter()
            .filter_map(|i| {
                let s = f.score(&i.haystack)?;
                let title_bonus = f.score(&i.title).map(|t| t as i64 / 2).unwrap_or(0);
                let mut it = i.clone();
                it.score = s as i64 + title_bonus + fre.bonus(&i.key);
                Some(it)
            })
            .collect();
        // Drop stragglers: scattered keyword hits far below the best real match.
        let best = scored.iter().map(|i| i.score - fre.bonus(&i.key)).max().unwrap_or(0);
        scored.retain(|i| (i.score - fre.bonus(&i.key)) * 100 >= best * 55);
        scored.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.len().cmp(&b.title.len())));
        for (section, max) in [(Section::Applications, 6), (Section::Windows, 5), (Section::Commands, 5)] {
            out.extend(scored.iter().filter(|i| i.section == section).take(max).cloned());
        }

        // Files (searched in the background; shown when ready).
        if query.chars().count() >= 2 {
            let hits = self.file_hits.borrow();
            if hits.0 == query {
                out.extend(hits.1.iter().cloned());
            }
        }

        if let Some(w) = web_fallback {
            out.push(w);
        }
        out
    }

    /// Rebuild the list. `reset` jumps the selection back to the top.
    fn refresh(self: &Rc<Self>, reset: bool) {
        let query = self.entry.text().trim().to_owned();
        if query.chars().count() >= 2 && self.file_hits.borrow().0 != query {
            self.search_files_async(query.clone());
        }
        let keep = (!reset).then(|| self.selected_item().map(|i| i.key)).flatten();
        let t = Instant::now();
        let items = self.compute(&query);
        log_slow("launcher compute", t, format!("{:?} → {} items", query, items.len()));
        let sel = keep.and_then(|k| items.iter().position(|i| i.key == k)).unwrap_or(0);
        *self.results.borrow_mut() = items;
        self.selected.set(sel);
        let t = Instant::now();
        self.render();
        log_slow("launcher render", t, format!("{} rows", self.rows.borrow().len()));
    }

    fn selected_item(&self) -> Option<Item> {
        self.results.borrow().get(self.selected.get()).cloned()
    }

    fn render(self: &Rc<Self>) {
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        let mut rows = Vec::new();
        match self.mode.get() {
            Mode::Results => {
                let results = self.results.borrow();
                let mut last: Option<Section> = None;
                for (i, it) in results.iter().enumerate() {
                    if last != Some(it.section) {
                        let h = mono(it.section.title());
                        h.add_css_class("section-title");
                        h.add_css_class("launcher-section");
                        h.set_xalign(0.0);
                        self.list.append(&h);
                        last = Some(it.section);
                    }
                    let row = self.build_row(i, &it.icon, &it.title, &it.subtitle, &it.accessory);
                    self.list.append(&row);
                    rows.push(row);
                }
                if results.is_empty() {
                    let l = gtk::Label::new(Some("No results"));
                    l.add_css_class("hint");
                    l.add_css_class("launcher-empty");
                    self.list.append(&l);
                }
            }
            Mode::Actions => {
                let item = self.selected_item();
                let h = mono(&format!("ACTIONS · {}", item.as_ref().map(|i| i.title.to_uppercase()).unwrap_or_default()));
                h.add_css_class("section-title");
                h.add_css_class("launcher-section");
                h.set_xalign(0.0);
                h.set_ellipsize(pango::EllipsizeMode::End);
                self.list.append(&h);
                for (i, a) in item.iter().flat_map(|it| it.actions.iter()).enumerate() {
                    let hint = match i {
                        0 => "↵",
                        1 => "CTRL ↵",
                        _ => "",
                    };
                    let glyph = Icon::Glyph(match a.run {
                        Run::Copy(_) => "\u{f0c5}",
                        Run::Exec(_) | Run::Shell(_) => "\u{f04b}",
                        _ => "\u{f08e}",
                    });
                    let row = self.build_row(i, &glyph, &a.label, "", hint);
                    self.list.append(&row);
                    rows.push(row);
                }
            }
        }
        *self.rows.borrow_mut() = rows;
        self.sync_selection();
        self.fit_height();
    }

    /// GTK shrinks this popup with its content but won't grow it again on its
    /// own (e.g. when file results arrive later), so size it explicitly.
    fn fit_height(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(l) = weak.upgrade() else { return };
            let (_, nat, _, _) = l.frame.measure(gtk::Orientation::Vertical, WIDTH);
            if l.window.height() != nat {
                l.window.set_default_size(WIDTH, nat);
            }
        });
    }

    fn build_row(self: &Rc<Self>, i: usize, icon: &Icon, title: &str, subtitle: &str, accessory: &str) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.add_css_class("launcher-row");
        row.append(&icon_tile(icon));
        let t = gtk::Label::new(Some(title));
        t.add_css_class("row-title");
        t.set_ellipsize(pango::EllipsizeMode::End);
        t.set_xalign(0.0);
        row.append(&t);
        let s = gtk::Label::new(Some(subtitle));
        s.add_css_class("row-subtitle");
        s.set_ellipsize(pango::EllipsizeMode::End);
        s.set_xalign(0.0);
        s.set_hexpand(true);
        row.append(&s);
        if !accessory.is_empty() {
            let a = mono(accessory);
            a.add_css_class("row-accessory");
            row.append(&a);
        }
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_released(move |_, _, _, _| {
            if let Some(l) = weak.upgrade() {
                l.selected_set(i);
                l.enter(false);
            }
        });
        row.add_controller(click);
        row.set_cursor_from_name(Some("pointer"));
        row
    }

    fn selected_set(self: &Rc<Self>, i: usize) {
        match self.mode.get() {
            Mode::Results => self.selected.set(i),
            Mode::Actions => self.action_sel.set(i),
        }
        self.sync_selection();
    }

    fn sync_selection(self: &Rc<Self>) {
        let sel = match self.mode.get() {
            Mode::Results => self.selected.get(),
            Mode::Actions => self.action_sel.get(),
        };
        for (i, r) in self.rows.borrow().iter().enumerate() {
            set_class(r, "selected", i == sel);
        }
        self.scroll_to(sel);
        self.update_footer();
        self.update_preview();
    }

    fn scroll_to(self: &Rc<Self>, i: usize) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(l) = weak.upgrade() else { return };
            let rows = l.rows.borrow();
            let Some(r) = rows.get(i) else { return };
            let Some(b) = r.compute_bounds(&l.list) else { return };
            let adj = l.scroller.vadjustment();
            let (top, bottom) = (b.y() as f64, (b.y() + b.height()) as f64);
            // Keep section headers visible above the first row.
            if top - 32.0 < adj.value() {
                adj.set_value((top - 32.0).max(0.0));
            } else if bottom > adj.value() + adj.page_size() {
                adj.set_value(bottom - adj.page_size());
            }
        });
    }

    fn update_footer(&self) {
        if let Some((key, _)) = self.armed.borrow().as_ref() {
            if let Some(it) = self.results.borrow().iter().find(|i| &i.key == key) {
                self.foot_left.set_text(&format!("PRESS ↵ AGAIN TO {}", it.title.to_uppercase()));
                self.foot_left.add_css_class("warn");
                return;
            }
        }
        self.foot_left.remove_css_class("warn");
        match self.mode.get() {
            Mode::Actions => {
                self.foot_left.set_text("ACTIONS");
                self.foot_right.set_text("↵ RUN · ESC BACK");
            }
            Mode::Results => match self.selected_item() {
                Some(it) => {
                    self.foot_left.set_text(it.section.title());
                    let primary = it.actions.first().map(|a| a.label.to_uppercase()).unwrap_or_default();
                    let more = if it.actions.len() > 1 { " · CTRL K ACTIONS" } else { "" };
                    self.foot_right.set_text(&format!("↵ {primary}{more} · ESC"));
                }
                None => {
                    self.foot_left.set_text("");
                    self.foot_right.set_text("ESC CLOSE");
                }
            },
        }
    }

    fn update_preview(&self) {
        let t = Instant::now();
        self.update_preview_inner();
        log_slow("launcher preview", t, self.selected_item().and_then(|i| i.preview).map(|p| p.display().to_string()).unwrap_or_default());
    }

    fn update_preview_inner(&self) {
        while let Some(c) = self.preview.first_child() {
            self.preview.remove(&c);
        }
        let path = (self.mode.get() == Mode::Results)
            .then(|| self.selected_item().and_then(|i| i.preview))
            .flatten();
        let Some(path) = path else {
            self.preview.set_visible(false);
            return;
        };
        self.preview.set_visible(true);
        let meta = std::fs::metadata(&path).ok();
        let (ctype, _) = gio::content_type_guess(Some(&path), None::<&[u8]>);
        let ctype = ctype.to_string();

        if ctype.starts_with("image/") {
            let pic = gtk::Picture::for_filename(&path);
            pic.set_content_fit(gtk::ContentFit::Contain);
            pic.set_can_shrink(true);
            pic.set_size_request(PREVIEW_WIDTH - 40, 200);
            pic.add_css_class("preview-image");
            self.preview.append(&pic);
        } else if (ctype.starts_with("text/") || ctype == "application/json" || ctype == "application/toml")
            && meta.as_ref().is_some_and(|m| m.len() < 512 * 1024)
        {
            let text: String = std::fs::read_to_string(&path)
                .unwrap_or_default()
                .lines()
                .take(28)
                .map(|l| l.chars().take(60).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            let l = gtk::Label::new(Some(&text));
            l.add_css_class("preview-text");
            l.set_xalign(0.0);
            l.set_yalign(0.0);
            l.set_vexpand(true);
            l.set_wrap(false);
            self.preview.append(&l);
        } else {
            let tile = icon_tile_sized(&sources::file_icon(&path), 48);
            tile.add_css_class("preview-icon");
            tile.set_halign(gtk::Align::Center);
            self.preview.append(&tile);
        }

        let name = gtk::Label::new(Some(&path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
        name.add_css_class("device-name");
        name.set_xalign(0.0);
        name.set_ellipsize(pango::EllipsizeMode::Middle);
        self.preview.append(&name);
        let mut info = vec![sources::tilde(path.parent().unwrap_or(&path))];
        if let Some(m) = &meta {
            if m.is_file() {
                info.push(human_size(m.len()));
            }
            if let Ok(t) = m.modified() {
                if let Ok(d) = glib::DateTime::from_unix_local(
                    t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0),
                ) {
                    if let Ok(s) = d.format("%d %b %Y · %H:%M") {
                        info.push(s.to_uppercase());
                    }
                }
            }
        }
        let l = mono(&info.join("\n"));
        l.add_css_class("section-title");
        l.set_xalign(0.0);
        l.set_ellipsize(pango::EllipsizeMode::Middle);
        self.preview.append(&l);
    }

    // ───────────── Keys ─────────────

    fn step(self: &Rc<Self>, d: i32) {
        let n = self.rows.borrow().len();
        if n == 0 {
            return;
        }
        let cur = match self.mode.get() {
            Mode::Results => self.selected.get(),
            Mode::Actions => self.action_sel.get(),
        } as i32;
        self.disarm();
        self.selected_set((cur + d).rem_euclid(n as i32) as usize);
    }

    fn escape(self: &Rc<Self>) {
        if self.mode.get() == Mode::Actions {
            self.mode.set(Mode::Results);
            self.render();
        } else if !self.entry.text().is_empty() {
            self.entry.set_text("");
        } else {
            self.hide();
        }
    }

    fn toggle_actions(self: &Rc<Self>) {
        match self.mode.get() {
            Mode::Actions => self.mode.set(Mode::Results),
            Mode::Results => {
                if self.selected_item().is_none_or(|i| i.actions.is_empty()) {
                    return;
                }
                self.action_sel.set(0);
                self.mode.set(Mode::Actions);
            }
        }
        self.disarm();
        self.render();
    }

    fn enter(self: &Rc<Self>, secondary: bool) {
        let Some(item) = self.selected_item() else { return };
        let idx = match self.mode.get() {
            Mode::Actions => self.action_sel.get(),
            Mode::Results => usize::from(secondary && item.actions.len() > 1),
        };
        let Some(action) = item.actions.get(idx).cloned() else { return };

        // Dangerous commands want a second Enter.
        if item.confirm && !self.armed.borrow().as_ref().is_some_and(|(k, _)| *k == item.key) {
            self.arm(&item.key);
            return;
        }
        self.disarm();
        if item.section != Section::Calculator {
            self.frecency.borrow_mut().record(&item.key);
        }
        self.hide();
        self.execute(action);
    }

    fn arm(self: &Rc<Self>, key: &str) {
        self.disarm();
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(CONFIRM_TIMEOUT, move || {
            if let Some(l) = weak.upgrade() {
                l.armed.borrow_mut().take();
                l.update_footer();
            }
        });
        *self.armed.borrow_mut() = Some((key.to_owned(), id));
        self.update_footer();
    }

    fn disarm(&self) {
        if let Some((_, id)) = self.armed.borrow_mut().take() {
            id.remove();
        }
    }

    fn execute(&self, action: Action) {
        match action.run {
            Run::Desktop(p) => run(&["gio", "launch", &p.display().to_string()]),
            Run::Open(target) => run(&["gio", "open", &target]),
            Run::Spawn(argv) => {
                // setsid -f: the program outlives papershell (and its hot reloads).
                let mut v = vec!["setsid", "-f"];
                v.extend(argv.iter().map(String::as_str));
                run(&v);
            }
            Run::Exec(argv) => {
                let v: Vec<&str> = argv.iter().map(String::as_str).collect();
                run(&v);
            }
            Run::Copy(text) => {
                if let Some(d) = gdk::Display::default() {
                    d.clipboard().set_text(&text);
                }
            }
            Run::Shell(cmd) => (self.cb.shell)(cmd),
        }
    }
}
