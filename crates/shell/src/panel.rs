//! Panels: paper cards that drop down from the bar (audio, network, ...).
//!
//! On X11 they are override-redirect windows, so bspwm leaves them alone and we
//! place them exactly under the bar cell that opened them. A panel closes when:
//!   * its bar cell is clicked again,
//!   * another panel opens,
//!   * the pointer leaves it (after a short grace period),
//!   * bspwm focus moves to another window or desktop.
//! While a password is being typed, only the first two (and Escape) count.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{glib, prelude::*};

use crate::bar::BAR_HEIGHT;
use crate::x11;

const LEAVE_GRACE: Duration = Duration::from_millis(450);

pub struct Panel {
    window: gtk::Window,
    width: i32,
    /// Where the next show should place the window (root coordinates).
    pos: Cell<(i32, i32)>,
    /// The pointer has been inside since the panel opened.
    entered: Cell<bool>,
    /// Something is being typed: stay open, keep the keyboard.
    typing: Cell<bool>,
    close_timer: RefCell<Option<glib::SourceId>>,
    on_hide: RefCell<Vec<Box<dyn Fn()>>>,
}

impl Panel {
    pub fn new(app: &gtk::Application, name: &str, width: i32, content: &impl IsA<gtk::Widget>) -> Rc<Self> {
        let window = gtk::Window::builder()
            .application(app)
            .title(format!("papershell {name}"))
            .decorated(false)
            .resizable(false)
            .default_width(width)
            .build();
        window.add_css_class("papershell");
        window.add_css_class("panel");
        window.add_css_class(&format!("panel-{name}"));

        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("panel-frame");
        frame.set_size_request(width, -1);
        frame.append(content);
        window.set_child(Some(&frame));

        let panel = Rc::new(Panel {
            window,
            width,
            pos: Cell::new((0, 0)),
            entered: Cell::new(false),
            typing: Cell::new(false),
            close_timer: RefCell::new(None),
            on_hide: RefCell::new(Vec::new()),
        });

        // Become override-redirect and jump into place before the first map.
        let weak = Rc::downgrade(&panel);
        panel.window.connect_realize(move |w| {
            let (Some(p), Some(id)) = (weak.upgrade(), x11::xid(w)) else { return };
            let (x, y) = p.pos.get();
            if let Err(e) = x11::make_popup(id, x, y) {
                eprintln!("papershell: panel setup failed: {e}");
            }
        });

        // Close after the pointer leaves (once it has been inside).
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&panel);
        motion.connect_enter(move |_, _, _| {
            if let Some(p) = weak.upgrade() {
                p.entered.set(true);
                p.cancel_close();
                // The focus follows the pointer, here too.
                if p.typing.get() {
                    p.take_keyboard();
                }
            }
        });
        let weak = Rc::downgrade(&panel);
        motion.connect_leave(move |_| {
            let Some(p) = weak.upgrade() else { return };
            if !p.entered.get() {
                return;
            }
            let weak = Rc::downgrade(&p);
            let id = glib::timeout_add_local_once(LEAVE_GRACE, move || {
                if let Some(p) = weak.upgrade() {
                    p.close_timer.borrow_mut().take();
                    if !p.typing.get() {
                        p.hide();
                    }
                }
            });
            p.cancel_close();
            *p.close_timer.borrow_mut() = Some(id);
        });
        panel.window.add_controller(motion);

        // Escape closes too (when the panel has keyboard focus).
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&panel);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk::gdk::Key::Escape {
                if let Some(p) = weak.upgrade() {
                    p.hide();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        panel.window.add_controller(keys);

        // GTK holds on to a window's size as long as the content fits in somehow,
        // squeezing lists that could scroll. Follow the size it wants instead.
        // (Runs only while the panel is shown.)
        let height = Cell::new(0);
        panel.window.add_tick_callback(move |w, _| {
            if let Some(c) = w.child() {
                let (_, natural, _, _) = c.measure(gtk::Orientation::Vertical, width);
                if height.replace(natural) != natural {
                    w.set_default_size(width, natural);
                }
            }
            glib::ControlFlow::Continue
        });
        x11::return_focus_after(&panel.window);

        panel
    }

    fn cancel_close(&self) {
        if let Some(id) = self.close_timer.borrow_mut().take() {
            id.remove();
        }
    }

    pub fn is_open(&self) -> bool {
        self.window.is_visible()
    }

    /// Open right-aligned to `x_right` (root x of the cell's right edge), under the bar.
    pub fn show_at(&self, x_right: i32) {
        let pos = (x_right - self.width, BAR_HEIGHT);
        self.pos.set(pos);
        self.entered.set(false);
        self.cancel_close();
        if let Some(id) = x11::xid(&self.window) {
            let _ = x11::move_xy(id, pos.0, pos.1);
        }
        self.window.present();
        // GTK may move a window on map; put it back.
        let w = self.window.clone();
        glib::idle_add_local_once(move || {
            if let Some(id) = x11::xid(&w) {
                let _ = x11::move_xy(id, pos.0, pos.1);
            }
        });
    }

    pub fn hide(&self) {
        if !self.is_open() {
            return;
        }
        self.cancel_close();
        self.window.set_visible(false);
        for f in self.on_hide.borrow().iter() {
            f();
        }
    }

    /// Focus moved elsewhere. Half-typed things stay.
    pub fn hide_unless_typing(&self) {
        if !self.typing.get() {
            self.hide();
        }
    }

    /// While typing, the panel has the keyboard and doesn't close by itself.
    pub fn set_typing(&self, on: bool) {
        self.typing.set(on);
        if on {
            self.take_keyboard();
        }
    }

    fn take_keyboard(&self) {
        if let Some(id) = x11::xid(&self.window).filter(|_| self.is_open()) {
            let _ = x11::focus(id);
        }
    }

    pub fn toggle_at(&self, x_right: i32) {
        if self.is_open() {
            self.hide();
        } else {
            self.show_at(x_right);
        }
    }

    pub fn connect_hide(&self, f: impl Fn() + 'static) {
        self.on_hide.borrow_mut().push(Box::new(f));
    }
}

/// Root-x of the right edge of `widget` (which lives in a bar on monitor at `mon_x`).
pub fn right_edge(widget: &impl IsA<gtk::Widget>, mon_x: i32) -> i32 {
    let w = widget.as_ref();
    let Some(root) = w.root() else { return mon_x };
    match w.compute_bounds(&root) {
        Some(b) => mon_x + (b.x() + b.width()).round() as i32,
        None => mon_x,
    }
}
