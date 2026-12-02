//! Windows about screens: "keep these changes?" and the numbers of Identify.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};
use papershell_core::displays::{pending, profiles, server};
use papershell_core::hotreload;

use crate::x11::{self, Rect};

const NUMERALS: [&str; 8] = ["一", "二", "三", "四", "五", "六", "七", "八"];
const WIDTH: i32 = 440;

pub fn mono(s: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.add_css_class("label-mono");
    l.add_css_class(class);
    l.set_xalign(0.0);
    l
}

pub fn plain(s: &str, class: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

/// A window the window manager leaves alone, at a fixed place.
pub fn popup(app: &gtk::Application, title: &str, child: &impl IsA<gtk::Widget>, at: Rc<Cell<(i32, i32)>>) -> gtk::Window {
    let w = gtk::Window::builder().application(app).title(title).decorated(false).resizable(false).build();
    w.add_css_class("papershell");
    w.set_child(Some(child));
    w.connect_realize(move |w| {
        if let Some(id) = x11::xid(w) {
            let (x, y) = at.get();
            if let Err(e) = x11::make_popup(id, x, y) {
                eprintln!("papershell: popup setup failed: {e}");
            }
        }
    });
    w
}

/// The connected monitors as GDK places them: connector and rectangle.
fn monitors() -> Vec<(String, Rect)> {
    let Some(d) = gdk::Display::default() else { return Vec::new() };
    let list = d.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| {
            let g = m.geometry();
            let r = Rect { x: g.x(), y: g.y(), w: g.width() as u32, h: g.height() as u32 };
            (m.connector().map(|c| c.to_string()).unwrap_or_default(), r)
        })
        .collect()
}

/// The main screen (or any).
fn main_monitor() -> Option<Rect> {
    let setup = server::read().ok();
    let primary = setup.as_ref().and_then(|s| s.screens.iter().find(|s| s.primary)).map(|s| s.connector.clone());
    let all = monitors();
    all.iter().find(|(c, _)| Some(c) == primary.as_ref()).or(all.first()).map(|(_, r)| *r)
}

/// Show each screen's number and name on it for a moment.
pub fn identify(app: &gtk::Application) {
    let Ok(setup) = server::read() else { return };
    let file = profiles::load().unwrap_or_default();
    for (connector, r) in monitors() {
        let Some(i) = setup.screens.iter().position(|s| s.connector == connector) else { continue };
        let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
        b.add_css_class("ident");
        let n = gtk::Label::new(Some(&NUMERALS.get(i).map_or_else(|| (i + 1).to_string(), |s| s.to_string())));
        n.add_css_class("ident-number");
        b.append(&n);
        let name = gtk::Label::new(Some(&file.name_of(&setup.screens[i])));
        name.add_css_class("ident-name");
        b.append(&name);
        let (_, w, _, _) = b.measure(gtk::Orientation::Horizontal, -1);
        let (_, h, _, _) = b.measure(gtk::Orientation::Vertical, w);
        let at = Rc::new(Cell::new((r.x + (r.w as i32 - w) / 2, r.y + (r.h as i32 - h) / 2)));
        let win = popup(app, "papershell identify", &b, at.clone());
        win.present();
        // The measured size is only exact once it's on screen.
        let weak = win.downgrade();
        glib::timeout_add_local_once(Duration::from_millis(30), move || {
            let Some(w) = weak.upgrade() else { return };
            if let Some(id) = x11::xid(&w) {
                let (x, y) = (r.x + (r.w as i32 - w.width()) / 2, r.y + (r.h as i32 - w.height()) / 2);
                let _ = x11::move_xy(id, x, y);
            }
        });
        glib::timeout_add_local_once(Duration::from_millis(2500), move || win.destroy());
    }
}

/// Asks whether to keep a layout that's being tried. Only the question: the
/// watchdog process is what takes it back.
pub struct Confirm {
    window: gtk::Window,
    at: Rc<Cell<(i32, i32)>>,
    count: gtk::Label,
    cells: Vec<gtk::Box>,
    keep: gtk::Button,
    /// The try being shown.
    id: Cell<u64>,
    _watch: RefCell<Option<gio::FileMonitor>>,
}

impl Confirm {
    pub fn start(app: &gtk::Application) -> Rc<Self> {
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 14);
        frame.add_css_class("disp-card");
        frame.set_size_request(WIDTH, -1);
        frame.append(&mono("DISPLAYS", "section-title"));
        frame.append(&plain("Keep these changes?", "disp-title"));
        let count = plain("", "disp-text");
        frame.append(&count);
        let meter = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let cells: Vec<gtk::Box> = (0..pending::SECONDS)
            .map(|_| {
                let c = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                c.add_css_class("meter-cell");
                c.add_css_class("disp-cell");
                c.set_hexpand(true);
                meter.append(&c);
                c
            })
            .collect();
        frame.append(&meter);
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        foot.set_halign(gtk::Align::End);
        foot.set_margin_top(6);
        let btn = |label: &str, class: &str| {
            let b = gtk::Button::new();
            b.add_css_class(class);
            b.set_cursor_from_name(Some("pointer"));
            b.set_child(Some(&mono(label, "btn-label")));
            foot.append(&b);
            b
        };
        let back = btn("REVERT", "btn-outline");
        let keep = btn("KEEP", "btn-solid");
        frame.append(&foot);

        let at = Rc::new(Cell::new((0, 0)));
        let window = popup(app, "papershell displays", &frame, at.clone());
        x11::hold_focus(&window);
        let c = Rc::new(Confirm { window, at, count, cells, keep, id: Cell::new(0), _watch: RefCell::default() });

        c.keep.connect_clicked(|_| answer(true));
        back.connect_clicked(|_| answer(false));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(|_, key, _, _| {
            if key == gdk::Key::Escape {
                answer(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        c.window.add_controller(keys);

        let weak = Rc::downgrade(&c);
        *c._watch.borrow_mut() = hotreload::watch(&pending::path(), Duration::from_millis(80), move || {
            if let Some(c) = weak.upgrade() {
                c.update();
            }
        });
        // A try may already be running: the shell restarts when screens change.
        let weak = Rc::downgrade(&c);
        glib::timeout_add_local_once(Duration::from_millis(400), move || {
            if let Some(c) = weak.upgrade() {
                c.update();
            }
        });
        c
    }

    /// Show, refresh or hide, depending on what's pending.
    fn update(self: &Rc<Self>) {
        let Some(p) = pending::load().filter(|p| !p.left().is_zero()) else {
            self.id.set(0);
            self.window.set_visible(false);
            return;
        };
        let left = p.left().as_millis().div_ceil(1000) as usize;
        self.count.set_text(&format!("Going back to the previous layout in {left} s."));
        for (i, cell) in self.cells.iter().enumerate() {
            if i < left {
                cell.add_css_class("on");
            } else {
                cell.remove_css_class("on");
            }
        }
        let fresh = self.id.replace(p.id) != p.id;
        if fresh {
            self.show();
        }
        if fresh || self.window.is_visible() {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(250), move || {
                if let Some(c) = weak.upgrade().filter(|c| c.id.get() == p.id) {
                    c.update();
                }
            });
        }
    }

    fn show(self: &Rc<Self>) {
        let Some(r) = main_monitor() else { return };
        let frame = self.window.child().expect("frame");
        let (_, h, _, _) = frame.measure(gtk::Orientation::Vertical, WIDTH);
        self.at.set((r.x + (r.w as i32 - WIDTH) / 2, r.y + (r.h as i32 - h) / 2));
        if let Some(id) = x11::xid(&self.window) {
            let (x, y) = self.at.get();
            let _ = x11::move_xy(id, x, y);
        }
        self.window.present();
        for delay in [40u64, 200] {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(c) = weak.upgrade().filter(|c| c.window.is_visible()) else { return };
                if let Some(id) = x11::xid(&c.window) {
                    let (x, y) = c.at.get();
                    let _ = x11::move_xy(id, x, y);
                    let _ = x11::focus(id);
                }
                c.keep.grab_focus();
            });
        }
    }
}

fn answer(keep: bool) {
    // Reverting waits for the monitors; not on the UI's time.
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || if keep { pending::keep() } else { pending::revert() }).await;
        if let Ok(Err(e)) = r {
            eprintln!("papershell: displays: {e}");
        }
    });
}
