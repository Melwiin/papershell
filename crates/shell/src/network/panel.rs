//! The network panel: what's connected, and the Wi-Fi networks around.
//!
//! A network opens up in place: a password field for new ones, a way out of
//! the one in use. Rows stay where they are while the panel is open.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::{glib, pango, prelude::*};
use papershell_core::icon::Icon;
use papershell_core::network::agent::Request;
use papershell_core::network::model::{Network as Found, band};
use papershell_core::qr;
use papershell_core::network::{Connectivity, Link, Network, Security, State};

use super::{HOTSPOT, VPN, WIFI, WIRED, connected, speed, trouble};
use crate::audio::Meter;
use crate::display_cards::{mono, plain};
use crate::parts::{OnOff, button, clear, footer, head, hint, set_class};

const LOCK: &str = "\u{f033e}";
const LIST_HEIGHT: i32 = 396;
const SCAN_SECONDS: u32 = 15;

pub struct Callbacks {
    /// A password is being typed (stay open, take the keyboard), or no longer.
    pub typing: Box<dyn Fn(bool)>,
    /// Show the panel: NetworkManager wants a password.
    pub show: Box<dyn Fn()>,
    /// Open the settings.
    pub settings: Box<dyn Fn()>,
    /// Open a web page.
    pub browse: Box<dyn Fn(&str)>,
}

pub struct NetworkPanel {
    pub widget: gtk::Box,
    net: Rc<Network>,
    call: Callbacks,
    now: gtk::Box,
    wifi: gtk::Box,
    switch: OnOff,
    scroller: gtk::ScrolledWindow,
    list: gtk::Box,
    hint: gtk::Label,
    rows: RefCell<Vec<Rc<Row>>>,
    hotspot: gtk::Box,
    hotspot_switch: OnOff,
    hotspot_body: gtk::Box,
    /// What the hotspot's part shows, and the code to join it, if that's shown.
    hotspot_shows: RefCell<String>,
    hotspot_code: RefCell<Option<String>>,
    vpn: gtk::Box,
    vpn_shows: RefCell<String>,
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
    lock: Icon,
    meter: Meter,
    /// Below the row while it's unfolded.
    detail: gtk::Box,
    entry: RefCell<Option<gtk::Entry>>,
}

/// The code to join a network with.
fn code(text: &str, name: &str) -> Option<qr::Code> {
    qr::Code::new(text, 5, &format!("QR code to join {name}"))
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
        let lock = Icon::new(LOCK, 16);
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
        let n = net.clone();
        let switch = OnOff::new(move |on| n.set_wifi(on));
        wifi.append(&head("WI-FI", &switch.widget));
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

        let hotspot = gtk::Box::new(gtk::Orientation::Vertical, 12);
        hotspot.add_css_class("section");
        let n = net.clone();
        let hotspot_switch = OnOff::new(move |on| match n.state().hotspot {
            Some(h) if !on && h.link != Link::Disconnected => n.leave(),
            h if on && h.as_ref().is_none_or(|h| h.link == Link::Disconnected) => n.start_hotspot(),
            _ => {}
        });
        hotspot.append(&head("HOTSPOT", &hotspot_switch.widget));
        let hotspot_body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        hotspot.append(&hotspot_body);
        widget.append(&hotspot);
        let vpn = gtk::Box::new(gtk::Orientation::Vertical, 12);
        vpn.add_css_class("section");
        widget.append(&vpn);

        let p = Rc::new(NetworkPanel {
            widget,
            net: net.clone(),
            call,
            now,
            wifi,
            switch,
            scroller,
            list,
            hint,
            rows: RefCell::default(),
            hotspot,
            hotspot_switch,
            hotspot_body,
            hotspot_shows: RefCell::default(),
            hotspot_code: RefCell::default(),
            vpn,
            vpn_shows: RefCell::default(),
            request: RefCell::default(),
            scanner: RefCell::default(),
            is_open: Cell::new(false),
        });
        let weak = Rc::downgrade(&p);
        p.widget.append(&footer(move || {
            if let Some(p) = weak.upgrade() {
                (p.call.settings)();
            }
        }));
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
        self.hotspot_code.take();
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
        self.switch.set(on);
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

        self.show_hotspot(st);
        self.show_vpn(st);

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
            let icon = Icon::new(glyph, 24);
            icon.add_css_class("net-icon");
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
        if let Some(h) = st.hotspot.as_ref().filter(|h| h.link != Link::Disconnected) {
            line(HOTSPOT, &h.hotspot.name, if h.link == Link::Connected { "Hotspot" } else { "Starting" }.into());
        }
        for v in st.vpns.iter().filter(|v| v.link == Link::Connected) {
            line(VPN, &v.name, "VPN".into());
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

    fn show_hotspot(self: &Rc<Self>, st: &State) {
        self.hotspot.set_visible(st.wifi.is_some() && st.wifi_on && !st.wifi_blocked);
        let link = st.hotspot.as_ref().map_or(Link::Disconnected, |h| h.link);
        self.hotspot_switch.set(link != Link::Disconnected);
        // Our own network isn't in the list, so its trouble is told here.
        let own = st.hotspot.as_ref().map(|h| h.hotspot.name.clone());
        let failed = st.failed.as_ref().filter(|(s, _)| {
            st.network(s).is_none() && own.as_ref().is_none_or(|n| n.as_bytes() == s.as_slice())
        });
        if link != Link::Connected {
            self.hotspot_code.take();
        }
        let key = format!("{:?} {failed:?} {:?} {}", st.hotspot, self.hotspot_code.borrow(), st.current().is_some());
        if *self.hotspot_shows.borrow() == key {
            return;
        }
        *self.hotspot_shows.borrow_mut() = key;
        let b = &self.hotspot_body;
        clear(b);
        match (&st.hotspot, link) {
            (Some(h), Link::Connected) => {
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                let t = hint(&format!("“{}” is open.", h.hotspot.name));
                t.set_hexpand(true);
                line.append(&t);
                let shown = self.hotspot_code.borrow().is_some();
                let (me, path, name) = (Rc::downgrade(self), h.path.clone(), h.hotspot.name.clone());
                line.append(&button(if shown { "HIDE" } else { "QR CODE" }, "btn-outline", move || {
                    let Some(p) = me.upgrade() else { return };
                    if p.hotspot_code.take().is_some() {
                        return p.show_hotspot(&p.net.state());
                    }
                    let (path, name) = (path.clone(), name.clone());
                    glib::spawn_future_local(async move {
                        if let Ok(password) = p.net.password(&path).await {
                            *p.hotspot_code.borrow_mut() = Some(qr::wifi(&name, Some(&password), false));
                            p.show_hotspot(&p.net.state());
                        }
                    });
                }));
                b.append(&line);
                if let Some(c) = self.hotspot_code.borrow().as_ref().and_then(|t| code(t, &h.hotspot.name)) {
                    b.append(&c);
                }
            }
            (_, Link::Connecting) => b.append(&hint("Starting…")),
            _ => match failed {
                Some((_, why)) => {
                    let l = hint(why);
                    set_class(&l, "net-trouble", true);
                    b.append(&l);
                }
                None if st.current().is_some() => b.append(&hint("Shares your connection. Starting it leaves the Wi-Fi network.")),
                None => b.append(&hint("Shares your connection over Wi-Fi.")),
            },
        }
    }

    fn show_vpn(self: &Rc<Self>, st: &State) {
        self.vpn.set_visible(!st.vpns.is_empty());
        let key = format!("{:?} {:?}", st.vpns, st.vpn_failed);
        if *self.vpn_shows.borrow() == key {
            return;
        }
        *self.vpn_shows.borrow_mut() = key;
        clear(&self.vpn);
        self.vpn.append(&mono("VPN", "section-title"));
        for v in &st.vpns {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            line.add_css_class("net-vpn");
            let names = gtk::Box::new(gtk::Orientation::Vertical, 3);
            names.set_hexpand(true);
            names.set_valign(gtk::Align::Center);
            let n = plain(&v.name, "device-name");
            n.set_wrap(false);
            n.set_ellipsize(pango::EllipsizeMode::End);
            names.append(&n);
            let failed = st.vpn_failed.as_ref().filter(|(p, _)| *p == v.path);
            if let Some((_, why)) = failed {
                let l = hint(why);
                set_class(&l, "net-trouble", true);
                names.append(&l);
            } else if v.link == Link::Connecting {
                names.append(&mono("CONNECTING", "net-about"));
            }
            line.append(&names);
            let (net, path) = (self.net.clone(), v.path.clone());
            let s = OnOff::new(move |on| net.set_vpn(&path, on));
            s.set(v.link != Link::Disconnected);
            s.widget.set_valign(gtk::Align::Center);
            line.append(&s.widget);
            self.vpn.append(&line);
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
        let sharable = matches!(n.security, Security::Open | Security::Psk | Security::Sae);
        if let Some(path) = n.saved.clone().filter(|_| !connecting && sharable) {
            let (me, row, name, open) = (Rc::downgrade(self), Rc::downgrade(r), n.name.clone(), n.security == Security::Open);
            h.append(&button("QR CODE", "btn-outline", move || {
                let (Some(p), Some(r)) = (me.upgrade(), row.upgrade()) else { return };
                let (path, name) = (path.clone(), name.clone());
                glib::spawn_future_local(async move {
                    let password = if open { None } else { p.net.password(&path).await.ok() };
                    if !r.unfolded() || !open && password.is_none() {
                        return;
                    }
                    // Once is enough.
                    let there = r.detail.first_child().is_some_and(|w| w.is::<qr::Code>());
                    if let Some(c) = code(&qr::wifi(&name, password.as_deref(), false), &name).filter(|_| !there) {
                        r.detail.prepend(&c);
                        p.scroll_to(&r);
                    }
                });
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
