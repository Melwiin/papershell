//! Parts of a page that follow something outside (the network, Bluetooth). Each
//! is filled again when what it shows changes, and only then, so that nothing
//! being typed elsewhere is lost.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{glib, prelude::*};

struct Slot {
    body: glib::WeakRef<gtk::Box>,
    shown: RefCell<String>,
    key: Box<dyn Fn() -> String>,
    fill: Box<dyn Fn(&gtk::Box)>,
}

impl Slot {
    /// False once it's gone.
    fn refresh(&self) -> bool {
        let Some(b) = self.body.upgrade() else { return false };
        let key = (self.key)();
        if *self.shown.borrow() == key {
            return true;
        }
        *self.shown.borrow_mut() = key;
        while let Some(c) = b.first_child() {
            b.remove(&c);
        }
        (self.fill)(&b);
        b.set_visible(b.first_child().is_some());
        true
    }
}

#[derive(Default)]
pub struct Live {
    slots: RefCell<Vec<Rc<Slot>>>,
    pending: Cell<bool>,
}

impl Live {
    /// `key` says what the part shows; when it differs, `fill` fills it anew.
    pub fn slot(&self, key: impl Fn() -> String + 'static, fill: impl Fn(&gtk::Box) + 'static) -> gtk::Widget {
        let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
        b.add_css_class("set-slot");
        let s = Rc::new(Slot {
            body: b.downgrade(),
            // Nothing shows this.
            shown: RefCell::new("\0".into()),
            key: Box::new(key),
            fill: Box::new(fill),
        });
        s.refresh();
        self.slots.borrow_mut().push(s);
        b.upcast()
    }

    /// Look again soon (not inside the signal handler of something in a slot).
    pub fn refresh(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(l) = weak.upgrade() else { return };
            l.pending.set(false);
            let all = l.slots.borrow().clone();
            let alive: Vec<bool> = all.iter().map(|s| s.refresh()).collect();
            let mut alive = alive.into_iter();
            // Slots added meanwhile stay.
            l.slots.borrow_mut().retain(|_| alive.next().unwrap_or(true));
        });
    }
}
