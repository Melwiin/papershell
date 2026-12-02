//! The network panel: what's connected, and the Wi-Fi networks around.
//!
//! A network opens up in place: a password field for new ones, a way out of
//! the one in use. Rows stay where they are while the panel is open.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{glib, pango, prelude::*};
use papershell_core::network::agent::Request;
use papershell_core::network::model::{Network as Found, band};
use papershell_core::network::{Connectivity, Link, Network, Security, State};

use super::{WIFI, WIRED, connected, set_class, speed, trouble};
use crate::audio::Meter;
use crate::display_cards::{mono, plain};

const LOCK: &str = "\u{f033e}";
const LIST_HEIGHT: i32 = 396;
const SCAN_SECONDS: u32 = 15;

pub struct Callbacks {
    /// A password is being typed (stay open, take the keyboard), or no longer.
    pub typing: Box<dyn Fn(bool)>,
    /// Show the panel: NetworkManager wants a password.
    pub show: Box<dyn Fn()>,
    /// Open a web page.
    pub browse: Box<dyn Fn(&str)>,
}

pub struct NetworkPanel {
    pub widget: gtk::Box,
    net: Rc<Network>,
    call: Callbacks,
    now: gtk::Box,
    wifi: gtk::Box,
    on: gtk::Button,
    off: gtk::Button,
    scroller: gtk::ScrolledWindow,
    list: gtk::Box,
    hint: gtk::Label,
    rows: RefCell<Vec<Rc<Row>>>,
    /// NetworkManager is waiting for this password.
    request: RefCell<Option<Rc<Request>>>,
    scanner: RefCell<Option<glib::SourceId>>,
    is_open: Cell<bool>,
}

/// One network in the list.
struct Row {
    ssid: Vec<u8>,
    widget: gtk::Box,
    button: gtk::Button,
    name: gtk::Label,
    note: gtk::Label,
    lock: gtk::Label,
    meter: Meter,
    /// Below the row while it's unfolded.
    detail: gtk::Box,
    entry: RefCell<Option<gtk::Entry>>,
}

fn button(label: &str, class: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class(class);
    b.set_cursor_from_name(Some("pointer"));
    b.set_child(Some(&mono(label, "btn-label")));
    b.connect_clicked(move |_| f());
    b
}

fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

fn hint(text: &str) -> gtk::Label {
    let l = plain(text, "hint");
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

impl Row {
    fn new(ssid: Vec<u8>) -> Rc<Row> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("net-row");
        let button = gtk::Button::new();
        button.add_css_class("device-row");
        button.set_cursor_from_name(Some("pointer"));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let mark = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        mark.add_css_class("mark");
        mark.set_valign(gtk::Align::Center);
        let name = plain("", "net-name");
        name.set_xalign(0.0);
        name.set_hexpand(true);
        name.set_ellipsize(pango::EllipsizeMode::End);
        let note = mono("", "net-note");
        let lock = plain(LOCK, "icon");
        lock.add_css_class("net-lock");
        let meter = Meter::new(4);
        for w in [mark.upcast_ref::<gtk::Widget>(), name.upcast_ref(), note.upcast_ref(), lock.upcast_ref(), meter.widget.upcast_ref()] {
            line.append(w);
        }
        button.set_child(Some(&line));
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 10);
        detail.add_css_class("net-detail");
        detail.set_visible(false);
        widget.append(&button);
        widget.append(&detail);
        Rc::new(Row { ssid, widget, button, name, note, lock, meter, detail, entry: RefCell::default() })
    }

    fn update(&self, n: &Found, failed: bool) {
        self.name.set_text(&n.name);
        let note = match n.link {
            Link::Connected => "CONNECTED",
            Link::Connecting => "CONNECTING",
            _ if failed => "FAILED",
            _ if n.saved.is_some() => "SAVED",
            _ => "",
        };
        self.note.set_text(note);
        self.note.set_visible(!note.is_empty());
        set_class(&self.note, "warn", note == "FAILED");
        // Keeps its width, so the meters line up.
        self.lock.set_opacity(if n.security == Security::Open { 0.0 } else { 1.0 });
        self.meter.set(n.bars() * 25);
        set_class(&self.button, "selected", n.link == Link::Connected);
        set_class(&self.button, "busy", n.link == Link::Connecting);
        let label = format!("{}, {} of 4 bars{}", n.name, n.bars(), if note.is_empty() { String::new() } else { format!(", {}", note.to_lowercase()) });
        self.button.update_property(&[gtk::accessible::Property::Label(&label)]);
    }

    fn unfolded(&self) -> bool {
        // Not is_visible(): that's false for everything in a hidden panel.
        self.detail.get_visible()
    }
}

impl NetworkPanel {
    pub fn new(net: &Rc<Network>, call: Callbacks) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("network-panel");

        let now = gtk::Box::new(gtk::Orientation::Vertical, 12);
        now.add_css_class("section");
        widget.append(&now);

        let wifi = gtk::Box::new(gtk::Orientation::Vertical, 14);
        wifi.add_css_class("section");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let title = mono("WI-FI", "section-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        title.set_valign(gtk::Align::Center);
        head.append(&title);
        let seg = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        seg.add_css_class("segmented");
        let segment = |label: &str| {
            let b = gtk::Button::new();
            b.add_css_class("seg");
            b.set_cursor_from_name(Some("pointer"));
            b.set_child(Some(&mono(label, "btn-label")));
            seg.append(&b);
            b
        };
        let (on, off) = (segment("ON"), segment("OFF"));
        head.append(&seg);
        wifi.append(&head);
        let hint = hint("");
        wifi.append(&hint);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("device-list");
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(LIST_HEIGHT)
            .child(&list)
            .build();
        wifi.append(&scroller);
        widget.append(&wifi);

        let p = Rc::new(NetworkPanel {
            widget,
            net: net.clone(),
            call,
            now,
            wifi,
            on,
            off,
            scroller,
            list,
            hint,
            rows: RefCell::default(),
            request: RefCell::default(),
            scanner: RefCell::default(),
            is_open: Cell::new(false),
        });
        for (b, v) in [(&p.on, true), (&p.off, false)] {
            let n = net.clone();
            b.connect_clicked(move |_| n.set_wifi(v));
        }
        let weak = Rc::downgrade(&p);
        net.connect(move |st| {
            if let Some(p) = weak.upgrade() {
                p.update(st);
            }
        });
        p
    }

    /// The panel is about to be shown.
    pub fn opened(self: &Rc<Self>) {
        if self.is_open.replace(true) {
            return;
        }
        // Sort anew.
        if self.request.borrow().is_none() {
            self.fold_all();
            self.drop_rows();
        }
        self.update(&self.net.state());
        self.net.scan();
        let n = Rc::downgrade(&self.net);
        let id = glib::timeout_add_seconds_local(SCAN_SECONDS, move || match n.upgrade() {
            Some(n) => {
                n.scan();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        *self.scanner.borrow_mut() = Some(id);
    }

    /// The panel was hidden: forget half-typed passwords.
    pub fn closed(&self) {
        self.is_open.set(false);
        if let Some(id) = self.scanner.take() {
            id.remove();
        }
        self.refuse();
        self.fold_all();
        self.net.clear_failure();
    }

    /// No password: stop trying to connect.
    fn refuse(&self) {
        if let Some(r) = self.request.take() {
            self.net.leave();
            r.cancel();
        }
    }

    /// NetworkManager asks for a password.
    pub fn ask(self: &Rc<Self>, r: Rc<Request>) {
        let Some(found) = self.net.state().network(&r.ssid).cloned() else { return r.cancel() };
        if let Some(old) = self.request.replace(Some(r.clone())) {
            old.cancel();
        }
        (self.call.show)();
        self.update(&self.net.state());
        self.fold_all();
        let Some(row) = self.row(&r.ssid) else { return };
        let why = if r.again { "That password doesn't work. Try again." } else { "" };
        self.password_form(&row, &found, why);
    }

    /// NetworkManager isn't waiting any more.
    pub fn ask_no_more(&self, connection: &str) {
        let gone = self.request.borrow().as_ref().is_some_and(|r| r.connection == connection);
        if gone {
            self.request.take();
            self.fold_all();
        }
    }

    fn row(&self, ssid: &[u8]) -> Option<Rc<Row>> {
        self.rows.borrow().iter().find(|r| r.ssid == ssid).cloned()
    }

    fn drop_rows(&self) {
        for r in self.rows.take() {
            self.list.remove(&r.widget);
        }
    }

    fn fold(&self, r: &Row) {
        r.detail.set_visible(false);
        // Takes the typed password with it.
        let had = r.entry.take();
        clear(&r.detail);
        if had.is_some() {
            (self.call.typing)(false);
        }
    }

    fn fold_all(&self) {
        let rows = self.rows.borrow().clone();
        for r in rows.iter().filter(|r| r.unfolded()) {
            self.fold(r);
        }
    }

    // ───────────── What it shows ─────────────

    fn update(self: &Rc<Self>, st: &State) {
        if !self.is_open.get() {
            return;
        }
        self.show_now(st);

        self.wifi.set_visible(st.wifi.is_some());
        let on = st.wifi_on && !st.wifi_blocked;
        set_class(&self.on, "selected", on);
        set_class(&self.off, "selected", !on);
        let listed = on && !st.networks.is_empty();
        self.scroller.set_visible(listed);
        self.hint.set_visible(!listed);
        self.hint.set_text(match () {
            _ if st.wifi_blocked => "Switched off by a key or switch on the computer.",
            _ if !on => "Wi-Fi is off.",
            _ => "Looking for networks…",
        });

        // Known rows keep their place; what's gone goes, unless it's in use here.
        let mut rows = self.rows.borrow().clone();
        rows.retain(|r| {
            let keep = on && (st.network(&r.ssid).is_some() || r.unfolded());
            if !keep {
                self.fold(r);
                self.list.remove(&r.widget);
            }
            keep
        });
        for n in st.networks.iter().filter(|_| on) {
            let row = match rows.iter().find(|r| r.ssid == n.ssid) {
                Some(r) => r.clone(),
                None => {
                    let r = Row::new(n.ssid.clone());
                    let (p, weak) = (Rc::downgrade(self), Rc::downgrade(&r));
                    r.button.connect_clicked(move |_| {
                        if let (Some(p), Some(r)) = (p.upgrade(), weak.upgrade()) {
                            p.clicked(&r);
                        }
                    });
                    self.list.append(&r.widget);
                    rows.push(r.clone());
                    r
                }
            };
            row.update(n, st.failed.as_ref().is_some_and(|(s, _)| *s == n.ssid));
        }
        *self.rows.borrow_mut() = rows.clone();

        // Say why it didn't work, where it was tried.
        if let Some((ssid, why)) = &st.failed {
            if let Some(r) = rows.iter().find(|r| r.ssid == *ssid && !r.unfolded()) {
                self.say(r, why);
            }
        }
    }

    fn show_now(self: &Rc<Self>, st: &State) {
        clear(&self.now);
        self.now.append(&{
            let t = mono("NETWORK", "section-title");
            t.set_xalign(0.0);
            t
        });
        let line = |glyph: &str, name: &str, about: String| {
            let h = gtk::Box::new(gtk::Orientation::Horizontal, 14);
            let icon = plain(glyph, "icon");
            icon.add_css_class("net-icon");
            icon.set_width_request(24);
            h.append(&icon);
            let v = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let n = plain(name, "device-name");
            n.set_xalign(0.0);
            n.set_ellipsize(pango::EllipsizeMode::End);
            v.append(&n);
            if !about.is_empty() {
                let l = mono(&about.to_uppercase(), "net-about");
                l.set_xalign(0.0);
                v.append(&l);
            }
            h.append(&v);
            self.now.append(&h);
        };
        let join = |parts: &[&str]| parts.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
        for w in st.wired.iter().filter(|w| matches!(w.link, Link::Connected | Link::Connecting)) {
            let about = match w.link {
                Link::Connected => join(&[&speed(w.speed * 1000), w.address.as_deref().unwrap_or("")]),
                _ => "Connecting".into(),
            };
            line(WIRED, "Wired", about);
        }
        if let (Some(w), Some(n)) = (&st.wifi, st.current()) {
            let about = match w.link {
                Link::Connected => join(&[band(n.frequency), &speed(w.bitrate), w.address.as_deref().unwrap_or("")]),
                _ => "Connecting".into(),
            };
            line(WIFI[n.bars() as usize], &n.name, about);
        }
        if !connected(st) && st.current().is_none() {
            self.now.append(&hint(if st.running { "Not connected." } else { "NetworkManager isn't running." }));
        }
        if let Some(why) = trouble(st) {
            let h = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            let l = plain(why, "net-trouble");
            l.set_xalign(0.0);
            l.set_wrap(true);
            l.set_hexpand(true);
            h.append(&l);
            if st.connectivity == Connectivity::Portal && !st.check_uri.is_empty() {
                // Any plain page: the network answers with its own.
                let (me, uri) = (Rc::downgrade(self), st.check_uri.clone());
                let b = button("SIGN IN", "btn-outline", move || {
                    if let Some(p) = me.upgrade() {
                        (p.call.browse)(&uri);
                    }
                });
                b.set_valign(gtk::Align::Center);
                h.append(&b);
            }
            self.now.append(&h);
        }
    }

    // ───────────── What a click does ─────────────

    fn clicked(self: &Rc<Self>, r: &Rc<Row>) {
        let unfolded = r.unfolded();
        let failed = self.net.state().failed.filter(|(s, _)| *s == r.ssid).is_some();
        // Folding away a question answers it with no.
        let asked = self.request.borrow().is_some();
        self.refuse();
        self.fold_all();
        self.net.clear_failure();
        let st = self.net.state();
        let Some(n) = st.network(&r.ssid) else { return };
        match n.link {
            Link::Connected | Link::Connecting => {
                if !unfolded && !asked {
                    self.details(r, n);
                }
            }
            // After a failure, offer another password.
            _ if failed && n.security.needs_password() => self.password_form(r, n, ""),
            _ if unfolded => {}
            _ if n.saved.is_some() || !n.security.needs_password() && n.security != Security::Enterprise => {
                self.net.join(&n.ssid, None);
            }
            _ if n.security == Security::Enterprise => {
                self.say(r, "This network needs a user name and password, which isn't supported yet.");
            }
            _ => self.password_form(r, n, ""),
        }
    }

    fn unfold(&self, r: &Row) {
        r.detail.set_visible(true);
    }

    fn say(&self, r: &Row, text: &str) {
        clear(&r.detail);
        let l = hint(text);
        r.detail.append(&l);
        self.unfold(r);
    }

    fn details(self: &Rc<Self>, r: &Rc<Row>, n: &Found) {
        clear(&r.detail);
        let connecting = n.link == Link::Connecting;
        let h = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        h.set_halign(gtk::Align::End);
        if let Some(path) = n.saved.clone().filter(|_| !connecting) {
            let me = Rc::downgrade(self);
            let row = Rc::downgrade(r);
            h.append(&button("FORGET", "btn-outline", move || {
                if let (Some(p), Some(r)) = (me.upgrade(), row.upgrade()) {
                    p.fold(&r);
                    p.net.forget(&path);
                }
            }));
        }
        let (me, row) = (Rc::downgrade(self), Rc::downgrade(r));
        h.append(&button(if connecting { "CANCEL" } else { "DISCONNECT" }, "btn-solid", move || {
            if let (Some(p), Some(r)) = (me.upgrade(), row.upgrade()) {
                p.fold(&r);
                p.net.leave();
            }
        }));
        r.detail.append(&h);
        self.unfold(r);
    }

    fn password_form(self: &Rc<Self>, r: &Rc<Row>, n: &Found, why: &str) {
        clear(&r.detail);
        let entry = gtk::Entry::new();
        entry.add_css_class("auth-entry");
        entry.add_css_class("net-entry");
        entry.set_visibility(false);
        entry.set_input_purpose(gtk::InputPurpose::Password);
        entry.set_hexpand(true);
        entry.set_placeholder_text(Some("Password"));
        entry.update_property(&[gtk::accessible::Property::Label(&format!("Password for {}", n.name))]);
        let status = plain(why, "auth-status");
        status.set_xalign(0.0);
        status.set_wrap(true);
        status.set_visible(!why.is_empty());
        set_class(&status, "warn", !why.is_empty());

        let show = {
            let e = entry.downgrade();
            button("SHOW", "btn-outline", move || {
                if let Some(e) = e.upgrade() {
                    e.set_visibility(!gtk::prelude::EntryExt::is_visible(&e));
                    e.grab_focus_without_selecting();
                }
            })
        };
        let b = show.downgrade();
        entry.connect_visibility_notify(move |e| {
            if let Some(l) = b.upgrade().and_then(|b| b.child()).and_downcast::<gtk::Label>() {
                l.set_text(if gtk::prelude::EntryExt::is_visible(e) { "HIDE" } else { "SHOW" });
            }
        });
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        line.append(&entry);
        line.append(&show);

        let submit: Rc<dyn Fn()> = {
            let (me, row, entry, status) = (Rc::downgrade(self), Rc::downgrade(r), entry.downgrade(), status.downgrade());
            let security = n.security;
            Rc::new(move || {
                let (Some(p), Some(r), Some(e), Some(s)) = (me.upgrade(), row.upgrade(), entry.upgrade(), status.upgrade())
                else {
                    return;
                };
                let password = e.text();
                if let Some(why) = security.complain(&password) {
                    s.set_text(why);
                    s.add_css_class("warn");
                    s.set_visible(true);
                    e.grab_focus();
                    return;
                }
                p.submit(&r, &password);
            })
        };
        let f = submit.clone();
        entry.connect_activate(move |_| f());
        let foot = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        foot.set_halign(gtk::Align::End);
        let (me, row) = (Rc::downgrade(self), Rc::downgrade(r));
        foot.append(&button("CANCEL", "btn-outline", move || {
            if let (Some(p), Some(r)) = (me.upgrade(), row.upgrade()) {
                p.refuse();
                p.fold(&r);
                p.net.clear_failure();
            }
        }));
        foot.append(&button("CONNECT", "btn-solid", move || submit()));

        r.detail.append(&line);
        r.detail.append(&status);
        r.detail.append(&foot);
        *r.entry.borrow_mut() = Some(entry.clone());
        self.unfold(r);
        (self.call.typing)(true);
        entry.grab_focus();
        self.scroll_to(r);
    }

    fn submit(&self, r: &Rc<Row>, password: &str) {
        let asked = self.request.borrow_mut().take_if(|q| q.ssid == r.ssid);
        self.fold(r);
        match asked {
            Some(q) => q.answer(password),
            None => self.net.join(&r.ssid, Some(password)),
        }
    }

    /// Bring the whole row into view, once it has its new size.
    fn scroll_to(&self, r: &Rc<Row>) {
        let (w, list, adj) = (r.widget.downgrade(), self.list.downgrade(), self.scroller.vadjustment());
        glib::timeout_add_local_once(std::time::Duration::from_millis(60), move || {
            let (Some(w), Some(list)) = (w.upgrade(), list.upgrade()) else { return };
            let Some(b) = w.compute_bounds(&list) else { return };
            adj.clamp_page(b.y() as f64, (b.y() + b.height()) as f64);
        });
    }
}
