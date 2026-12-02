//! The popups. One window each, stacked in a corner; they never take focus.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::{glib, prelude::*};

use super::card::{self, WIDTH};
use super::model::{Notification, Urgency};
use super::Center;
use crate::bar::BAR_HEIGHT;
use crate::config::Notifications as Config;
use crate::display_cards::popup;
use crate::x11::{self, Rect};

const MARGIN: i32 = 14;
const GAP: i32 = 10;

struct Toast {
    n: RefCell<Notification>,
    window: gtk::Window,
    frame: gtk::Box,
    line: gtk::DrawingArea,
    at: Rc<Cell<(i32, i32)>>,
    /// Microseconds left, and since when (0: not running).
    left: Cell<i64>,
    total: Cell<i64>,
    since: Cell<i64>,
}

impl Toast {
    fn remaining(&self) -> i64 {
        match self.since.get() {
            0 => self.left.get(),
            t => self.left.get() - (glib::monotonic_time() - t),
        }
    }
    fn pause(&self) {
        self.left.set(self.remaining());
        self.since.set(0);
    }
    fn resume(&self) {
        if self.total.get() > 0 && self.since.get() == 0 {
            self.since.set(glib::monotonic_time());
        }
    }
}

pub struct Toasts {
    app: gtk::Application,
    center: Weak<Center>,
    shown: RefCell<Vec<Rc<Toast>>>,
    waiting: RefCell<VecDeque<Notification>>,
    mon: Cell<Option<Rect>>,
    corner: RefCell<String>,
    max: Cell<usize>,
}

impl Toasts {
    pub fn new(app: &gtk::Application, center: Weak<Center>) -> Rc<Self> {
        Rc::new(Toasts {
            app: app.clone(),
            center,
            shown: RefCell::default(),
            waiting: RefCell::default(),
            mon: Cell::new(None),
            corner: RefCell::default(),
            max: Cell::new(4),
        })
    }

    /// The popup this one replaces (transient ones aren't in the hub).
    pub fn find(&self, n: &Notification) -> Option<u32> {
        let shown = self.shown.borrow();
        let same = |o: &Notification| {
            (n.id != 0 && o.id == n.id) || (!n.tag.is_empty() && o.tag == n.tag && o.app == n.app)
        };
        shown.iter().find(|t| same(&t.n.borrow())).map(|t| t.n.borrow().id)
    }

    pub fn show(self: &Rc<Self>, n: Notification, mon: Rect, cfg: &Config) {
        *self.corner.borrow_mut() = cfg.position.clone();
        self.max.set(cfg.max.clamp(1, 10) as usize);
        let known = self.shown.borrow().iter().find(|t| t.n.borrow().id == n.id).cloned();
        if let Some(t) = known {
            // In place: same spot, new content, new time.
            *t.n.borrow_mut() = n;
            self.fill(&t, cfg);
            return self.arrange();
        }
        self.waiting.borrow_mut().retain(|w| w.id != n.id);
        if self.shown.borrow().len() >= self.max.get() && n.urgency != Urgency::Critical {
            self.waiting.borrow_mut().push_back(n);
            return;
        }
        if self.shown.borrow().is_empty() {
            self.mon.set(Some(mon));
        }
        self.open(n, cfg);
    }

    fn open(self: &Rc<Self>, n: Notification, cfg: &Config) {
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("toast");
        frame.set_size_request(WIDTH, -1);
        let line = gtk::DrawingArea::new();
        line.add_css_class("toast-line");
        line.set_content_height(2);
        // Off screen until its place is known.
        let at = Rc::new(Cell::new((-4000, -4000)));
        let window = popup(&self.app, "papershell notification", &frame, at.clone());
        window.add_css_class("toast-window");
        window.set_focusable(false);
        window.set_can_focus(false);
        let t = Rc::new(Toast {
            n: RefCell::new(n),
            window,
            frame,
            line,
            at,
            left: Cell::new(0),
            total: Cell::new(0),
            since: Cell::new(0),
        });

        let weak = Rc::downgrade(&t);
        t.line.set_draw_func(move |a, c, w, h| {
            let Some(t) = weak.upgrade().filter(|t| t.total.get() > 0) else { return };
            let part = (t.remaining() as f64 / t.total.get() as f64).clamp(0.0, 1.0);
            let k = a.color();
            c.set_source_rgba(k.red().into(), k.green().into(), k.blue().into(), k.alpha().into());
            c.rectangle(0.0, 0.0, w as f64 * part, h as f64);
            let _ = c.fill();
        });
        // The pointer on it stops the clock.
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&t);
        motion.connect_enter(move |_, _, _| {
            if let Some(t) = weak.upgrade() {
                t.pause();
            }
        });
        let weak = Rc::downgrade(&t);
        motion.connect_leave(move |_| {
            if let Some(t) = weak.upgrade() {
                t.resume();
            }
        });
        t.window.add_controller(motion);

        self.shown.borrow_mut().push(t.clone());
        self.fill(&t, cfg);
        self.arrange();
        // Not `present`: that asks for focus.
        t.window.set_visible(true);
        self.run(&t);
        let weak = Rc::downgrade(self);
        for ms in [20u64, 90] {
            let weak = weak.clone();
            // The exact height is known once it's on screen.
            glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                if let Some(s) = weak.upgrade() {
                    s.arrange();
                }
            });
        }
    }

    fn fill(&self, t: &Rc<Toast>, cfg: &Config) {
        let Some(center) = self.center.upgrade() else { return };
        while let Some(c) = t.frame.first_child() {
            t.frame.remove(&c);
        }
        let n = t.n.borrow().clone();
        t.frame.append(&card::build(&center, &n, 4));
        t.frame.append(&t.line);
        if n.urgency == Urgency::Critical {
            t.frame.add_css_class("critical");
        } else {
            t.frame.remove_css_class("critical");
        }
        let us = n.duration(cfg).map_or(0, |ms| ms as i64 * 1000);
        let hovered = t.total.get() > 0 && t.since.get() == 0;
        t.total.set(us);
        t.left.set(us);
        t.since.set(0);
        if !hovered {
            t.resume();
        }
        let (_, h, _, _) = t.frame.measure(gtk::Orientation::Vertical, WIDTH);
        t.window.set_default_size(WIDTH, h);
    }

    /// Count down.
    fn run(self: &Rc<Self>, t: &Rc<Toast>) {
        let (weak, wt) = (Rc::downgrade(self), Rc::downgrade(t));
        glib::timeout_add_local(Duration::from_millis(40), move || {
            let (Some(s), Some(t)) = (weak.upgrade(), wt.upgrade()) else { return glib::ControlFlow::Break };
            if !s.shown.borrow().iter().any(|o| Rc::ptr_eq(o, &t)) {
                return glib::ControlFlow::Break;
            }
            if t.total.get() > 0 {
                t.line.queue_draw();
                if t.remaining() <= 0 {
                    let id = t.n.borrow().id;
                    s.close(id);
                    if let Some(c) = s.center.upgrade() {
                        c.timed_out(id);
                    }
                    return glib::ControlFlow::Break;
                }
            }
            glib::ControlFlow::Continue
        });
    }

    /// Take a popup away. True if there was one (or it was waiting).
    pub fn close(self: &Rc<Self>, id: u32) -> bool {
        let before = self.waiting.borrow().len();
        self.waiting.borrow_mut().retain(|n| n.id != id);
        let was_waiting = self.waiting.borrow().len() != before;
        let found = {
            let mut s = self.shown.borrow_mut();
            s.iter().position(|t| t.n.borrow().id == id).map(|i| s.remove(i))
        };
        let Some(t) = found else { return was_waiting };
        t.window.set_visible(false);
        // Not inside one of its own signal handlers.
        glib::idle_add_local_once(move || t.window.destroy());
        self.refill();
        self.arrange();
        true
    }

    /// Room again: the next ones that waited.
    fn refill(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(s) = weak.upgrade() else { return };
            let Some(c) = s.center.upgrade() else { return };
            while s.shown.borrow().len() < s.max.get() {
                let Some(n) = s.waiting.borrow_mut().pop_front() else { break };
                s.open(n, &c.config());
            }
        });
    }

    pub fn hide_all_but(self: &Rc<Self>, keep: Urgency) {
        let waiting: Vec<Notification> = self.waiting.borrow_mut().drain(..).collect();
        let ids: Vec<u32> = self
            .shown
            .borrow()
            .iter()
            .map(|t| t.n.borrow())
            .chain([])
            .filter(|n| n.urgency != keep)
            .map(|n| n.id)
            .collect();
        for id in ids.into_iter().chain(waiting.into_iter().map(|n| n.id)) {
            self.close(id);
            if let Some(c) = self.center.upgrade() {
                c.timed_out(id);
            }
        }
    }

    /// Put every popup in its place.
    fn arrange(&self) {
        let Some(m) = self.mon.get() else { return };
        let corner = self.corner.borrow();
        let (left, bottom) = (corner.ends_with("left"), corner.starts_with("bottom"));
        let x = if left { m.x + MARGIN } else { m.x + m.w as i32 - WIDTH - MARGIN };
        let mut y = if bottom { m.y + m.h as i32 - MARGIN } else { m.y + BAR_HEIGHT + MARGIN };
        for t in self.shown.borrow().iter() {
            let (_, h, _, _) = t.frame.measure(gtk::Orientation::Vertical, WIDTH);
            if t.window.height() != h {
                t.window.set_default_size(WIDTH, h);
            }
            if bottom {
                y -= h;
            }
            if t.at.replace((x, y)) != (x, y) || t.window.is_visible() {
                if let Some(id) = x11::xid(&t.window) {
                    let _ = x11::move_xy(id, x, y);
                }
            }
            y += if bottom { -GAP } else { h + GAP };
        }
    }
}
