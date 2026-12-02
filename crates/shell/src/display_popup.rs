//! The quick popup (like Win+P): how to use the screens, and saved profiles.
//! Only offers what the graphics driver can be trusted with.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, gio, glib, prelude::*};
use papershell_core::displays::layout::{self, Target, Use};
use papershell_core::displays::profiles::{self, File, Profile};
use papershell_core::displays::{Setup, server};
use papershell_core::util;

use crate::display_cards::{mono, plain, popup};
use crate::x11::{self, Rect};

const WIDTH: i32 = 440;

/// One line of the popup.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub title: String,
    pub detail: String,
    /// How it is now; choosing it changes nothing.
    pub used: bool,
    pub profile: Profile,
}

/// What can be chosen. `refused`: whether the driver can't do a layout.
pub fn choices(setup: &Setup, file: &File, refused: impl Fn(&[Target]) -> bool) -> Vec<Choice> {
    let now = layout::current(setup);
    let mut out: Vec<(Vec<Target>, Choice)> = Vec::new();
    let mut add = |targets: Vec<Target>, title: String, detail: &str| {
        let used = targets == now;
        if out.iter().any(|(t, _)| *t == targets) || (!used && refused(&targets)) {
            return;
        }
        if !layout::check(setup, &targets).errors.is_empty() {
            return;
        }
        let profile = layout::to_profile(&title, setup, &targets);
        out.push((targets, Choice { title, detail: detail.into(), used, profile }));
    };
    let mut fitting: Vec<_> =
        file.profiles.iter().filter_map(|p| p.matches(&setup.screens).map(|m| (p, m))).collect();
    fitting.sort_by_key(|(p, m)| (m.fit, std::cmp::Reverse(p.last_used)));
    let resolved: Vec<_> =
        fitting.iter().map(|(p, m)| (p.name.clone(), layout::resolve(p, m, setup).0)).collect();
    for (name, t) in &resolved {
        add(t.clone(), name.clone(), "Profile");
    }
    if setup.screens.len() > 1 {
        let extended = |t: &Vec<Target>| layout::in_use(setup, t) == Some(Use::Extend);
        let home = resolved.iter().map(|(_, t)| t).chain([&now]).find(|t| extended(t)).unwrap_or(&now);
        add(layout::reuse(setup, &now, home, Use::Extend), "Extend".into(), "All screens, side by side");
        add(layout::reuse(setup, &now, home, Use::Duplicate), "Duplicate".into(), "The same picture on all");
        for (i, s) in setup.screens.iter().enumerate() {
            let name = format!("Only {}", file.name_of(s));
            add(layout::reuse(setup, &now, home, Use::Only(i)), name, "The others off");
        }
    }
    out.into_iter().map(|(_, c)| c).collect()
}

pub struct DisplayPopup {
    window: gtk::Window,
    at: Rc<Cell<(i32, i32)>>,
    kicker: gtk::Label,
    title: gtk::Label,
    list: gtk::Box,
    note: gtk::Label,
    rows: RefCell<Vec<gtk::Button>>,
    items: RefCell<Vec<Choice>>,
    chosen: Cell<usize>,
}

impl DisplayPopup {
    pub fn new(app: &gtk::Application) -> Rc<Self> {
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("disp-card");
        frame.set_size_request(WIDTH, -1);
        let kicker = mono("DISPLAYS", "section-title");
        let title = plain("", "disp-title");
        title.set_margin_top(8);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("disp-list");
        list.set_margin_top(14);
        let note = plain("", "disp-text");
        note.set_margin_top(14);
        for w in [kicker.upcast_ref::<gtk::Widget>(), title.upcast_ref(), list.upcast_ref(), note.upcast_ref()] {
            frame.append(w);
        }
        let at = Rc::new(Cell::new((0, 0)));
        let window = popup(app, "papershell displays popup", &frame, at.clone());
        x11::hold_focus(&window);
        let p = Rc::new(DisplayPopup {
            window, at, kicker, title, list, note,
            rows: RefCell::default(),
            items: RefCell::default(),
            chosen: Cell::new(0),
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&p);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(p) = weak.upgrade() else { return glib::Propagation::Proceed };
            let n = p.rows.borrow().len().max(1);
            match key {
                gdk::Key::Escape => p.hide(),
                gdk::Key::Down | gdk::Key::Tab => p.mark((p.chosen.get() + 1) % n),
                gdk::Key::Up | gdk::Key::ISO_Left_Tab => p.mark((p.chosen.get() + n - 1) % n),
                gdk::Key::Return | gdk::Key::KP_Enter => p.pick(p.chosen.get()),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        p.window.add_controller(keys);
        p
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    /// Open on `mon` with everything that can be chosen.
    pub fn show(self: &Rc<Self>, mon: Rect) {
        let (setup, file) = match (server::read(), profiles::load()) {
            (Ok(s), Ok(f)) => (s, f),
            (Err(e), _) | (_, Err(e)) => return self.say(mon, "Something's wrong", &e),
        };
        let items = choices(&setup, &file, |t| server::refused(&setup, t).is_some());
        let note = if setup.screens.len() < 2 {
            "Only one screen is connected."
        } else if server::limited() {
            "Switching screens on or off, duplicating and rotating aren't offered: this graphics driver can freeze."
        } else {
            ""
        };
        self.fill("DISPLAYS", "Use the screens as", items, note);
        self.open(mon);
    }

    /// Just a message.
    pub fn say(self: &Rc<Self>, mon: Rect, title: &str, text: &str) {
        self.fill("DISPLAYS", title, Vec::new(), text);
        self.open(mon);
    }

    fn fill(self: &Rc<Self>, kicker: &str, title: &str, items: Vec<Choice>, note: &str) {
        self.kicker.set_text(kicker);
        self.title.set_text(title);
        self.note.set_text(note);
        self.note.set_visible(!note.is_empty());
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        let mut rows = Vec::new();
        let mut add = |title: &str, detail: &str, used: bool| {
            let b = gtk::Button::new();
            b.add_css_class("disp-row");
            b.set_cursor_from_name(Some("pointer"));
            b.set_focusable(false);
            let h = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("status-dot");
            if !used {
                dot.add_css_class("none");
            }
            dot.set_valign(gtk::Align::Center);
            h.append(&dot);
            let t = plain(title, "row-title");
            t.set_hexpand(true);
            h.append(&t);
            h.append(&plain(detail, "disp-text"));
            b.set_child(Some(&h));
            let (weak, i) = (Rc::downgrade(self), rows.len());
            b.connect_clicked(move |_| {
                if let Some(p) = weak.upgrade() {
                    p.pick(i);
                }
            });
            self.list.append(&b);
            rows.push(b);
        };
        for c in &items {
            add(&c.title, if c.used { "In use" } else { &c.detail }, c.used);
        }
        add("Display settings…", "", false);
        let start = items.iter().position(|c| c.used).unwrap_or(0);
        *self.rows.borrow_mut() = rows;
        *self.items.borrow_mut() = items;
        self.mark(start);
    }

    fn mark(&self, i: usize) {
        self.chosen.set(i);
        for (j, b) in self.rows.borrow().iter().enumerate() {
            if i == j {
                b.add_css_class("selected");
            } else {
                b.remove_css_class("selected");
            }
        }
    }

    fn pick(self: &Rc<Self>, i: usize) {
        self.hide();
        let Some(c) = self.items.borrow().get(i).cloned() else {
            return util::open_settings(Some("displays"));
        };
        if c.used {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || crate::displays::attempt(c.profile)).await;
            if let (Some(p), Ok(Err(e))) = (weak.upgrade(), r) {
                let (x, y) = p.at.get();
                p.fill("DISPLAYS", "Nothing was changed", Vec::new(), &e);
                p.place(x, y);
            }
        });
    }

    fn open(self: &Rc<Self>, mon: Rect) {
        let frame = self.window.child().expect("frame");
        let (_, h, _, _) = frame.measure(gtk::Orientation::Vertical, WIDTH);
        self.place(mon.x + (mon.w as i32 - WIDTH) / 2, mon.y + (mon.h as i32 - h) / 2);
    }

    fn place(self: &Rc<Self>, x: i32, y: i32) {
        self.at.set((x, y));
        self.window.set_default_size(WIDTH, -1);
        if let Some(id) = x11::xid(&self.window) {
            let _ = x11::move_xy(id, x, y);
        }
        self.window.present();
        for delay in [30u64, 160] {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(p) = weak.upgrade().filter(|p| p.is_open()) else { return };
                if let Some(id) = x11::xid(&p.window) {
                    let (x, y) = p.at.get();
                    let _ = x11::move_xy(id, x, y);
                    let _ = x11::focus(id);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use papershell_core::displays::{Active, Mode, Monitor, Screen};
    use papershell_core::displays::nvidia::forbidden;

    fn screen(connector: &str, socket: &str, x: i32) -> Screen {
        let mode = Mode::new(2560, 1440, 144.0);
        Screen {
            connector: connector.into(),
            socket: socket.into(),
            monitor: Monitor { vendor: "HKC".into(), product: 1, serial: "1".into(), name: "x".into() },
            modes: vec![mode, Mode::new(2560, 1440, 60.0)],
            native: Some((2560, 1440)),
            primary: x > 0,
            active: Some(Active { mode, x, y: 0, rotation: Default::default(), scaled: false }),
        }
    }
    fn desk() -> Setup {
        Setup {
            screens: vec![screen("DP-0", "a", 2560), screen("DP-2", "b", 0)],
            stale: vec![], sockets: vec![], max_active: 4, max_size: (32767, 32767),
        }
    }
    fn file() -> File {
        let mut slow = Profile::from_setup("Quiet", &desk());
        slow.screens.iter_mut().for_each(|s| s.hz = 60.0);
        File { profiles: vec![Profile::from_setup("Desk", &desk()), slow], ..File::default() }
    }
    fn titles(c: &[Choice]) -> Vec<String> {
        c.iter().map(|c| format!("{}{}", c.title, if c.used { "*" } else { "" })).collect()
    }

    #[test]
    fn everything_where_the_driver_is_fine() {
        let c = choices(&desk(), &file(), |_| false);
        // Extend is what "Desk" already is, so it isn't listed twice.
        assert_eq!(titles(&c), ["Desk*", "Quiet", "Duplicate", "Only HKC x", "Only HKC x"]);
    }

    #[test]
    fn only_the_safe_ones_on_a_limited_driver() {
        let d = desk();
        let c = choices(&d, &file(), |t| forbidden(&d, t).is_some());
        assert_eq!(titles(&c), ["Desk*", "Quiet"]);
    }

    #[test]
    fn one_screen_has_nothing_to_choose() {
        let mut d = desk();
        d.screens.pop();
        assert!(choices(&d, &file(), |_| false).is_empty());
    }
}
