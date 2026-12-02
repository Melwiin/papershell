//! The hub: a panel down the left edge with everything that arrived.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::{gdk, glib, prelude::*};

use super::card;
use super::model::groups;
use super::Center;
use crate::bar::BAR_HEIGHT;
use crate::display_cards::{mono, plain, popup};
use crate::x11::{self, Rect};

const WIDTH: i32 = card::WIDTH + 40;

pub struct Hub {
    window: gtk::Window,
    frame: gtk::Box,
    at: Rc<Cell<(i32, i32)>>,
    center: Weak<Center>,
    subtitle: gtk::Label,
    on: gtk::Button,
    off: gtk::Button,
    clear: gtk::Button,
    scroller: gtk::ScrolledWindow,
    /// Groups that are unfolded.
    open: RefCell<HashSet<String>>,
    building: Cell<bool>,
}

impl Hub {
    pub fn new(app: &gtk::Application, center: Weak<Center>) -> Rc<Self> {
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("hub");
        frame.set_size_request(WIDTH, -1);

        let head = gtk::Box::new(gtk::Orientation::Vertical, 14);
        head.add_css_class("hub-head");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let names = gtk::Box::new(gtk::Orientation::Vertical, 4);
        names.set_hexpand(true);
        names.append(&plain("Notifications", "hub-title"));
        let subtitle = mono("", "section-title");
        names.append(&subtitle);
        line.append(&names);
        let clear = gtk::Button::new();
        clear.add_css_class("btn-outline");
        clear.set_cursor_from_name(Some("pointer"));
        clear.set_valign(gtk::Align::Center);
        clear.set_child(Some(&mono("CLEAR ALL", "btn-label")));
        line.append(&clear);
        head.append(&line);

        let dnd = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let l = plain("Do not disturb", "hub-label");
        l.set_hexpand(true);
        l.set_valign(gtk::Align::Center);
        dnd.append(&l);
        let seg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        seg.add_css_class("segmented");
        let button = |s: &str| {
            let b = gtk::Button::new();
            b.add_css_class("seg");
            b.set_cursor_from_name(Some("pointer"));
            b.set_focusable(false);
            b.set_child(Some(&mono(s, "btn-label")));
            seg.append(&b);
            b
        };
        let (on, off) = (button("ON"), button("OFF"));
        dnd.append(&seg);
        head.append(&dnd);
        frame.append(&head);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .vexpand(true)
            .build();
        frame.append(&scroller);

        let at = Rc::new(Cell::new((0, BAR_HEIGHT)));
        let window = popup(app, "papershell hub", &frame, at.clone());
        x11::hold_focus(&window);
        let h = Rc::new(Hub {
            window,
            frame,
            at,
            center,
            subtitle,
            on,
            off,
            clear,
            scroller,
            open: RefCell::default(),
            building: Cell::new(false),
        });

        for (b, v) in [(&h.on, true), (&h.off, false)] {
            let c = h.center.clone();
            b.connect_clicked(move |_| {
                if let Some(c) = c.upgrade() {
                    c.set_do_not_disturb(v);
                }
            });
        }
        let c = h.center.clone();
        h.clear.connect_clicked(move |_| {
            if let Some(c) = c.upgrade() {
                let ids: Vec<u32> = c.all().iter().map(|n| n.id).collect();
                c.close_all(&ids);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&h);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(h) = weak.upgrade() {
                    h.hide();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        h.window.add_controller(keys);
        // "5M" becomes "6M" while it's open.
        let weak = Rc::downgrade(&h);
        glib::timeout_add_seconds_local(30, move || match weak.upgrade() {
            Some(h) => {
                h.changed();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        h
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    pub fn show(self: &Rc<Self>, mon: Rect) {
        self.open.borrow_mut().clear();
        self.build();
        self.scroller.vadjustment().set_value(0.0);
        let (x, y, h) = (mon.x, mon.y + BAR_HEIGHT, mon.h as i32 - BAR_HEIGHT);
        self.at.set((x, y));
        self.frame.set_size_request(WIDTH, h);
        self.window.set_default_size(WIDTH, h);
        if let Some(id) = x11::xid(&self.window) {
            let _ = x11::move_xy(id, x, y);
        }
        self.window.present();
        for ms in [30u64, 160] {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                let Some(h) = weak.upgrade().filter(|h| h.is_open()) else { return };
                if let Some(id) = x11::xid(&h.window) {
                    let (x, y) = h.at.get();
                    let _ = x11::move_xy(id, x, y);
                    let _ = x11::focus(id);
                }
            });
        }
    }

    /// Something about the notifications changed.
    pub fn changed(self: &Rc<Self>) {
        if !self.is_open() || self.building.replace(true) {
            return;
        }
        // Not inside a card's own click.
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(h) = weak.upgrade() else { return };
            let at = h.scroller.vadjustment().value();
            h.build();
            h.building.set(false);
            let weak = Rc::downgrade(&h);
            glib::timeout_add_local_once(Duration::from_millis(20), move || {
                if let Some(h) = weak.upgrade() {
                    h.scroller.vadjustment().set_value(at);
                }
            });
        });
    }

    fn build(self: &Rc<Self>) {
        let Some(c) = self.center.upgrade() else { return };
        let all = c.all();
        for (b, on) in [(&self.on, c.do_not_disturb()), (&self.off, !c.do_not_disturb())] {
            if on { b.add_css_class("selected") } else { b.remove_css_class("selected") }
        }
        self.clear.set_sensitive(!all.is_empty());
        self.subtitle.set_text(&match all.len() {
            0 => "NOTHING NEW".to_owned(),
            1 => "1 NOTIFICATION".to_owned(),
            n => format!("{n} NOTIFICATIONS"),
        });
        let list = gtk::Box::new(gtk::Orientation::Vertical, 18);
        list.add_css_class("hub-list");
        if all.is_empty() {
            let e = gtk::Box::new(gtk::Orientation::Vertical, 12);
            e.add_css_class("hub-empty");
            e.set_vexpand(true);
            e.set_valign(gtk::Align::Center);
            let k = gtk::Label::new(Some("静"));
            k.add_css_class("hub-empty-kanji");
            e.append(&k);
            let l = gtk::Label::new(Some("All quiet"));
            l.add_css_class("hint");
            e.append(&l);
            list.append(&e);
        }
        for g in groups(&all) {
            list.append(&self.group(&c, g.app, &g.items));
        }
        self.scroller.set_child(Some(&list));
    }

    fn group(self: &Rc<Self>, c: &Rc<Center>, app: &str, items: &[&super::model::Notification]) -> gtk::Box {
        let unfolded = self.open.borrow().contains(app);
        let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
        b.add_css_class("hub-group");
        let shown = if unfolded { items.len() } else { 1 };
        for n in &items[..shown] {
            b.append(&card::build(c, n, 8));
        }
        if items.len() > 1 {
            let foot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            foot.add_css_class("hub-foot");
            let link = |s: &str| {
                let l = gtk::Button::new();
                l.add_css_class("hub-link");
                l.set_cursor_from_name(Some("pointer"));
                l.set_focusable(false);
                l.set_child(Some(&mono(s, "btn-label")));
                l
            };
            let more =
                link(&if unfolded { "SHOW LESS".to_owned() } else { format!("{} MORE", items.len() - 1) });
            more.set_hexpand(true);
            more.set_halign(gtk::Align::Start);
            let (weak, name) = (Rc::downgrade(self), app.to_owned());
            more.connect_clicked(move |_| {
                let Some(h) = weak.upgrade() else { return };
                let mut o = h.open.borrow_mut();
                if !o.remove(&name) {
                    o.insert(name.clone());
                }
                drop(o);
                h.changed();
            });
            let clear = link(&format!("CLEAR {}", items.len()));
            let (weak, ids) = (self.center.clone(), items.iter().map(|n| n.id).collect::<Vec<_>>());
            clear.connect_clicked(move |_| {
                if let Some(c) = weak.upgrade() {
                    c.close_all(&ids);
                }
            });
            foot.append(&more);
            foot.append(&clear);
            b.append(&foot);
        }
        b
    }
}
