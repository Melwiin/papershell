//! Notifications: the desktop's notification service, popups, and the hub.
//!
//! * [`model`] decides (what's safe to show, what becomes a popup, rules),
//! * [`server`] speaks `org.freedesktop.Notifications`, so every app works,
//! * [`toasts`] are the popups, [`hub`] the panel on the left, [`card`] what
//!   both show,
//! * [`cli`] is `papershell notify`, for making and testing notifications.

mod card;
pub mod cli;
mod hub;
pub mod model;
mod server;
mod toasts;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use gtk::gdk_pixbuf::Pixbuf;
use papershell_core::icon::Icon;
use gtk::{glib, prelude::*};
use serde::{Deserialize, Serialize};

use crate::config::Notifications as Config;
use crate::util::run;
use crate::x11::Rect;
use hub::Hub;
use model::{Fate, Notification, Situation, Urgency, fate};
use toasts::Toasts;

/// The hub keeps this many.
const KEEP: usize = 100;

/// Why a notification is gone, as the spec numbers it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Closed {
    Expired = 1,
    Dismissed = 2,
    ByApp = 3,
}

/// Where popups go: the monitor's name and rectangle.
pub type Place = (String, Rect);

pub struct Surroundings {
    pub config: Box<dyn Fn() -> Config>,
    /// "focused" or "main".
    pub place: Box<dyn Fn(&str) -> Option<Place>>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    next: u32,
    do_not_disturb: bool,
    items: Vec<Notification>,
}

pub struct Center {
    around: Surroundings,
    /// Newest first.
    items: RefCell<Vec<Notification>>,
    /// Pictures, by notification.
    pictures: RefCell<HashMap<u32, Pixbuf>>,
    next: Cell<u32>,
    dnd: Cell<bool>,
    server: RefCell<Option<server::Server>>,
    toasts: Rc<Toasts>,
    hub: Rc<Hub>,
    listeners: RefCell<Vec<Box<dyn Fn(&Center)>>>,
    /// For actions of our own notifications ("papershell:…").
    own: RefCell<Option<Box<dyn Fn(&str)>>>,
    saving: Cell<bool>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// For this session only (it's in memory): messages don't belong on the disk.
fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("papershell-notifications.json"))
}

impl Center {
    pub fn start(app: &gtk::Application, around: Surroundings) -> Rc<Self> {
        let saved: Saved = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let c = Rc::new_cyclic(|weak: &Weak<Center>| Center {
            around,
            items: RefCell::new(saved.items),
            pictures: RefCell::default(),
            next: Cell::new(saved.next.max(1)),
            dnd: Cell::new(saved.do_not_disturb),
            server: RefCell::default(),
            toasts: Toasts::new(app, weak.clone()),
            hub: Hub::new(app, weak.clone()),
            listeners: RefCell::default(),
            own: RefCell::default(),
            saving: Cell::new(false),
        });
        server::start(&c);
        c
    }

    /// Called now and after every change.
    pub fn connect(&self, f: impl Fn(&Center) + 'static) {
        f(self);
        self.listeners.borrow_mut().push(Box::new(f));
    }

    /// Called for the actions of our own notifications.
    pub fn connect_own(&self, f: impl Fn(&str) + 'static) {
        *self.own.borrow_mut() = Some(Box::new(f));
    }

    fn changed(self: &Rc<Self>) {
        for f in self.listeners.borrow().iter() {
            f(self);
        }
        self.hub.changed();
        // Bursts are written once.
        if !self.saving.replace(true) {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                let Some(c) = weak.upgrade() else { return };
                c.saving.set(false);
                c.save();
            });
        }
    }

    fn save(&self) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let Some(p) = path() else { return };
        let saved =
            Saved { next: self.next.get(), do_not_disturb: self.dnd.get(), items: self.items.borrow().clone() };
        let Ok(text) = serde_json::to_string(&saved) else { return };
        let tmp = p.with_extension("tmp");
        let r = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .and_then(|_| std::fs::rename(&tmp, &p));
        if let Err(e) = r {
            eprintln!("papershell: saving notifications: {e}");
        }
    }

    // ───────────── Looking ─────────────

    pub fn all(&self) -> Vec<Notification> {
        self.items.borrow().clone()
    }

    pub fn unread(&self) -> usize {
        self.items.borrow().iter().filter(|n| !n.read).count()
    }

    pub fn do_not_disturb(&self) -> bool {
        self.dnd.get()
    }

    pub fn config(&self) -> Config {
        (self.around.config)()
    }

    fn picture(&self, id: u32) -> Option<Pixbuf> {
        self.pictures.borrow().get(&id).cloned()
    }

    fn place(&self, which: &str) -> Option<Place> {
        (self.around.place)(which)
    }

    // ───────────── Arriving and leaving ─────────────

    /// A notification arrived. Returns its id.
    pub fn add(self: &Rc<Self>, mut n: Notification, picture: Option<Pixbuf>) -> u32 {
        // Replaces an earlier one: by id, or by the app's tag for it.
        let old = {
            let items = self.items.borrow();
            let by_tag = || items.iter().find(|o| !n.tag.is_empty() && o.tag == n.tag && o.app == n.app);
            let known = items.iter().find(|o| n.id != 0 && o.id == n.id).or_else(by_tag).map(|o| o.id);
            known.or_else(|| self.toasts.find(&n))
        };
        n.id = match old {
            Some(id) => id,
            None => {
                let id = self.next.get();
                self.next.set(id.checked_add(1).unwrap_or(1));
                id
            }
        };
        n.time = now();
        let cfg = self.config();
        let place = self.place(&cfg.monitor);
        let now = Situation {
            do_not_disturb: self.dnd.get(),
            fullscreen: !cfg.over_fullscreen && place.as_ref().is_some_and(|(m, _)| fullscreen_on(m)),
            hub_open: self.hub.is_open(),
        };
        let fate = fate(&n, &cfg, now);
        self.items.borrow_mut().retain(|o| Some(o.id) != old);
        let id = n.id;
        if fate == Fate::Drop {
            self.toasts.close(id);
            self.signal_closed(id, Closed::Dismissed);
            self.changed();
            return id;
        }
        match picture {
            Some(p) => {
                self.pictures.borrow_mut().insert(id, p);
            }
            None => {
                self.pictures.borrow_mut().remove(&id);
            }
        }
        n.read = now.hub_open;
        if !n.transient {
            let mut items = self.items.borrow_mut();
            items.insert(0, n.clone());
            let keep = KEEP.min(items.len());
            let dropped: Vec<u32> = items.drain(keep..).map(|n| n.id).collect();
            drop(items);
            for id in dropped {
                self.forget(id, Closed::Expired);
            }
        }
        match (fate, place) {
            (Fate::Show, Some((_, r))) => self.toasts.show(n, r, &cfg),
            _ if n.transient => self.forget(id, Closed::Expired),
            _ => {
                self.toasts.close(id);
            }
        }
        self.changed();
        id
    }

    /// Gone for good, wherever it was.
    pub fn close(self: &Rc<Self>, id: u32, why: Closed) {
        let before = self.items.borrow().len();
        self.items.borrow_mut().retain(|n| n.id != id);
        let was_toast = self.toasts.close(id);
        if was_toast || self.items.borrow().len() != before {
            self.forget(id, why);
            self.changed();
        }
    }

    /// Several at once (a group, or all of them).
    pub fn close_all(self: &Rc<Self>, ids: &[u32]) {
        self.items.borrow_mut().retain(|n| !ids.contains(&n.id));
        for &id in ids {
            self.toasts.close(id);
            self.forget(id, Closed::Dismissed);
        }
        self.changed();
    }

    fn forget(&self, id: u32, why: Closed) {
        self.pictures.borrow_mut().remove(&id);
        self.signal_closed(id, why);
    }

    /// A popup's time is up. What's in the hub stays there.
    fn timed_out(self: &Rc<Self>, id: u32) {
        if !self.items.borrow().iter().any(|n| n.id == id) {
            self.forget(id, Closed::Expired);
        }
    }

    /// The user chose an action ("default": clicked it).
    pub fn act(self: &Rc<Self>, n: &Notification, action: &str) {
        if let Some(s) = self.server.borrow().as_ref() {
            s.invoked(n.id, action);
        }
        if action.starts_with("papershell:") {
            if let Some(f) = self.own.borrow().as_ref() {
                f(action);
            }
        }
        if !n.resident {
            self.close(n.id, Closed::Dismissed);
        }
    }

    pub fn open_link(&self, url: &str) {
        if model::safe_link(url) {
            run(&["gio", "open", url]);
        }
    }

    fn signal_closed(&self, id: u32, why: Closed) {
        if let Some(s) = self.server.borrow().as_ref() {
            s.closed(id, why);
        }
    }

    // ───────────── Hub and Do Not Disturb ─────────────

    pub fn set_do_not_disturb(self: &Rc<Self>, on: bool) {
        if self.dnd.replace(on) != on {
            if on {
                self.toasts.hide_all_but(Urgency::Critical);
            }
            self.changed();
        }
    }

    pub fn toggle_hub(self: &Rc<Self>, mon: Rect) {
        if self.hub.is_open() {
            return self.hub.hide();
        }
        // Everything is about to be seen.
        self.toasts.hide_all_but(Urgency::Critical);
        self.hub.show(mon);
        self.items.borrow_mut().iter_mut().for_each(|n| n.read = true);
        self.changed();
    }

    pub fn hide_hub(&self) {
        self.hub.hide();
    }

    pub fn hub_open(&self) -> bool {
        self.hub.is_open()
    }
}

/// Is a fullscreen window showing on this monitor?
fn fullscreen_on(monitor: &str) -> bool {
    std::process::Command::new("bspc")
        .args(["query", "-N", "-d", &format!("{monitor}:focused"), "-n", ".fullscreen.window"])
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
}

/// `papershell notifications …`, in the running shell. The text to print.
pub fn command(shell: &Rc<crate::shell::Shell>, args: &[&str]) -> Result<String, String> {
    let c = shell.notifications().ok_or("notifications aren't running")?;
    match args {
        [] | ["hub"] => shell.toggle_hub(None),
        ["list"] => {
            let line = |n: &Notification| {
                let new = if n.read { " " } else { "*" };
                format!("{new} {:>4}  {:<4} {:<20} {}\n", n.id, model::ago(n.time, now()), n.app, n.title)
            };
            return Ok(c.all().iter().map(line).collect());
        }
        ["list", "--json"] => {
            return serde_json::to_string_pretty(&c.all()).map(|s| s + "\n").map_err(|e| e.to_string());
        }
        ["clear"] => c.close_all(&c.all().iter().map(|n| n.id).collect::<Vec<_>>()),
        ["clear", "--app", app] => {
            let ids: Vec<u32> = c.all().iter().filter(|n| n.app.starts_with(app)).map(|n| n.id).collect();
            c.close_all(&ids);
        }
        ["close", id] => c.close(id.parse().map_err(|_| format!("\"{id}\" isn't an id"))?, Closed::Dismissed),
        ["act", id, action] => {
            let id: u32 = id.parse().map_err(|_| format!("\"{id}\" isn't an id"))?;
            let n = c.all().into_iter().find(|n| n.id == id).ok_or(format!("there is no notification {id}"))?;
            if !n.actions.iter().any(|a| a.id == *action) {
                return Err(format!("notification {id} has no action \"{action}\""));
            }
            c.act(&n, action);
        }
        ["dnd"] => return Ok(if c.do_not_disturb() { "on\n" } else { "off\n" }.into()),
        ["dnd", "on"] => c.set_do_not_disturb(true),
        ["dnd", "off"] => c.set_do_not_disturb(false),
        ["dnd", "toggle"] => c.set_do_not_disturb(!c.do_not_disturb()),
        _ => {
            return Err(
                "usage: papershell notifications [list [--json] | clear [--app NAME] | close ID | act ID ACTION | dnd [on|off|toggle]]".into(),
            );
        }
    }
    Ok(String::new())
}

/// The bell on the left of the bar.
pub fn cell(center: &Rc<Center>, on_click: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cell");
    b.add_css_class("bell");
    b.set_cursor_from_name(Some("pointer"));
    b.update_property(&[gtk::accessible::Property::Label("Notifications")]);
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = Icon::new("", 17);
    let count = gtk::Label::new(None);
    count.add_css_class("label-mono");
    count.add_css_class("bell-count");
    count.set_valign(gtk::Align::Center);
    h.append(&icon);
    h.append(&count);
    b.set_child(Some(&h));
    b.connect_clicked(move |_| on_click());
    let (b2, icon, count) = (b.downgrade(), icon.downgrade(), count.downgrade());
    center.connect(move |c| {
        let (Some(b), Some(icon), Some(count)) = (b2.upgrade(), icon.upgrade(), count.upgrade()) else { return };
        let n = c.unread();
        icon.set(if c.do_not_disturb() { "\u{f1f6}" } else { "\u{f0f3}" });
        count.set_text(&if n > 99 { "99+".into() } else { n.to_string() });
        count.set_visible(n > 0);
        for (class, on) in [("has-new", n > 0), ("quiet", c.do_not_disturb())] {
            if on { b.add_css_class(class) } else { b.remove_css_class(class) }
        }
    });
    b
}
