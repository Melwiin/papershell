//! Questions while pairing: a card in the middle of the screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gdk, glib, prelude::*};
use papershell_core::bluetooth::agent::{Ask, Question};
use papershell_core::bluetooth::{Bluetooth, Busy};

use crate::audio::Meter;
use crate::display_cards::{mono, plain, popup};
use crate::parts::{button, clear, set_class};
use crate::x11::{self, Rect};

const WIDTH: i32 = 440;

pub struct Pairing {
    pub window: gtk::Window,
    body: gtk::Box,
    at: Rc<Cell<(i32, i32)>>,
    bt: Rc<Bluetooth>,
    place: Box<dyn Fn() -> Option<Rect>>,
    question: RefCell<Option<Rc<Question>>>,
    /// How much of a shown code is typed.
    typed: RefCell<Option<Meter>>,
    entry: RefCell<Option<gtk::Entry>>,
    /// Off in tests: whoever is at the keyboard keeps it.
    pub may_focus: Cell<bool>,
}

/// "123 456" is easier to compare.
fn spaced(code: &str) -> String {
    match code.len() {
        6 if code.is_ascii() => format!("{} {}", &code[..3], &code[3..]),
        _ => code.to_owned(),
    }
}

impl Pairing {
    pub fn new(app: &gtk::Application, bt: &Rc<Bluetooth>, place: impl Fn() -> Option<Rect> + 'static) -> Rc<Self> {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
        body.add_css_class("disp-card");
        body.set_size_request(WIDTH, -1);
        let at = Rc::new(Cell::new((0, 0)));
        let window = popup(app, "papershell bluetooth", &body, at.clone());
        x11::hold_focus(&window);
        let p = Rc::new(Pairing {
            window,
            body,
            at,
            bt: bt.clone(),
            place: Box::new(place),
            question: RefCell::default(),
            typed: RefCell::default(),
            entry: RefCell::default(),
            may_focus: Cell::new(true),
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&p);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(p) = weak.upgrade() {
                    p.refuse();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        p.window.add_controller(keys);
        // A code to type elsewhere goes when pairing is over.
        let weak = Rc::downgrade(&p);
        bt.connect(move |st| {
            let Some(p) = weak.upgrade() else { return };
            let shown = p.question.borrow().clone().filter(|q| matches!(q.ask, Ask::Show { .. }));
            if let Some(q) = shown {
                let on = st.device(&q.device).is_some_and(|d| !d.paired && !d.connected);
                if !on {
                    p.hide();
                }
            }
        });
        p
    }

    pub fn ask(self: &Rc<Self>, q: Rc<Question>) {
        // The same code, with more of it typed.
        if let (Ask::Show { code, typed }, Some(old)) = (&q.ask, self.question.borrow().as_ref()) {
            if matches!(&old.ask, Ask::Show { code: c, .. } if c == code) && old.device == q.device {
                if let Some(m) = self.typed.borrow().as_ref() {
                    m.set((*typed * 100 / code.len().max(1)) as u32);
                }
                return;
            }
        }
        if let Some(old) = self.question.replace(Some(q.clone())) {
            old.refuse();
        }
        let st = self.bt.state();
        let device = st.device(&q.device);
        let name = device.map(|d| d.name.clone()).unwrap_or_else(|| "A device".into());
        // Nobody asked for this one: it must not catch an Enter meant for something else.
        let expected = device.is_some_and(|d| d.busy == Some(Busy::Pairing));
        self.build(&q, &name);
        self.show(expected && self.may_focus.get());
    }

    /// BlueZ isn't waiting any more.
    pub fn over(&self) {
        self.hide();
    }

    fn hide(&self) {
        self.question.take();
        self.typed.take();
        self.entry.take();
        self.window.set_visible(false);
        clear(&self.body);
    }

    fn refuse(&self) {
        let Some(q) = self.question.borrow().clone() else { return };
        self.hide();
        q.refuse();
        // That counts as stopping, not as a failure.
        self.bt.stop(&q.device);
    }

    fn accept(&self) {
        let Some(q) = self.question.borrow().clone() else { return };
        let code = self.entry.borrow().as_ref().map(|e| e.text().to_string()).unwrap_or_default();
        if let Some(why) = q.complain(&code) {
            let mut c = self.body.first_child();
            while let Some(w) = c {
                if let Some(l) = w.downcast_ref::<gtk::Label>().filter(|l| l.has_css_class("auth-status")) {
                    l.set_text(why);
                    l.set_visible(true);
                }
                c = w.next_sibling();
            }
            if let Some(e) = self.entry.borrow().as_ref() {
                e.grab_focus();
            }
            return;
        }
        self.hide();
        q.answer(&code);
    }

    fn build(self: &Rc<Self>, q: &Question, name: &str) {
        clear(&self.body);
        self.typed.take();
        self.entry.take();
        let (title, text, yes) = match &q.ask {
            Ask::Confirm(_) => (format!("Pair with {name}?"), "Does it show the same code?", Some("PAIR")),
            Ask::Pin | Ask::Passkey => (
                format!("Code for {name}"),
                "Type the code the device shows. Old devices without a screen often use 0000 or 1234.",
                Some("PAIR"),
            ),
            Ask::Show { .. } => (format!("Type this on {name}"), "Then press Enter there.", None),
            Ask::Pair => (format!("Pair with {name}?"), "It wants to pair with this computer.", Some("PAIR")),
            Ask::Connect => (format!("Let {name} connect?"), "It's paired, but doesn't connect by itself yet.", Some("ALLOW")),
        };
        self.body.append(&mono("BLUETOOTH", "section-title"));
        self.body.append(&plain(&title, "disp-title"));
        self.body.append(&plain(text, "disp-text"));
        match &q.ask {
            Ask::Confirm(code) => self.body.append(&mono(&spaced(code), "pair-code")),
            Ask::Show { code, typed } => {
                self.body.append(&mono(&spaced(code), "pair-code"));
                let m = Meter::new(code.len().clamp(1, 16));
                m.set((*typed * 100 / code.len().max(1)) as u32);
                self.body.append(&m.widget);
                *self.typed.borrow_mut() = Some(m);
            }
            Ask::Pin | Ask::Passkey => {
                let e = gtk::Entry::new();
                e.add_css_class("auth-entry");
                e.set_max_length(16);
                e.update_property(&[gtk::accessible::Property::Label(&title)]);
                let weak = Rc::downgrade(self);
                e.connect_activate(move |_| {
                    if let Some(p) = weak.upgrade() {
                        p.accept();
                    }
                });
                self.body.append(&e);
                let status = plain("", "auth-status");
                set_class(&status, "warn", true);
                status.set_visible(false);
                self.body.append(&status);
                *self.entry.borrow_mut() = Some(e);
            }
            _ => {}
        }
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        foot.set_halign(gtk::Align::End);
        foot.set_margin_top(6);
        let weak = Rc::downgrade(self);
        foot.append(&button("CANCEL", "btn-outline", move || {
            if let Some(p) = weak.upgrade() {
                p.refuse();
            }
        }));
        if let Some(yes) = yes {
            let weak = Rc::downgrade(self);
            foot.append(&button(yes, "btn-solid", move || {
                if let Some(p) = weak.upgrade() {
                    p.accept();
                }
            }));
        }
        self.body.append(&foot);
    }

    fn show(self: &Rc<Self>, take_focus: bool) {
        let Some(r) = (self.place)() else { return };
        let (_, h, _, _) = self.body.measure(gtk::Orientation::Vertical, WIDTH);
        self.at.set((r.x + (r.w as i32 - WIDTH) / 2, r.y + (r.h as i32 - h) / 2));
        self.window.set_default_size(WIDTH, -1);
        self.window.present();
        for delay in [0u64, 40, 200] {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                let Some(p) = weak.upgrade().filter(|p| p.window.is_visible()) else { return };
                if let Some(id) = x11::xid(&p.window) {
                    let (x, y) = p.at.get();
                    let _ = x11::move_xy(id, x, y);
                    if take_focus {
                        let _ = x11::focus(id);
                    }
                }
                if take_focus {
                    let entry = p.entry.borrow().clone();
                    match entry {
                        Some(e) => {
                            e.grab_focus_without_selecting();
                        }
                        None => {
                            p.window.child_focus(gtk::DirectionType::TabForward);
                        }
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes() {
        assert_eq!(super::spaced("123456"), "123 456");
        assert_eq!(super::spaced("0000"), "0000");
    }
}
