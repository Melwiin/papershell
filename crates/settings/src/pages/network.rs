//! Network: Wi-Fi, saved connections and their details.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use papershell_core::config::Change;
use papershell_core::network::model::{Network as Found, Saved, Settings, band};
use papershell_core::network::hotspot::{self, Hotspot};
use papershell_core::network::profile::{self, Ipv4, Metered, Profile, split_dns};
use papershell_core::network::{Link, Network, Security, State};

use papershell_core::qr;

use super::Page;
use crate::app::App;
use crate::live::Live;
use crate::widgets::{button, choices, field, mono, row, section, segmented, stepper, text, toggle, wide_row};

const WIFI: &str = "802-11-wireless";
const WIRED: &str = "802-3-ethernet";
/// How long new addresses are tried before they're taken back.
const TRY: Duration = Duration::from_secs(20);
const SCAN: u32 = 15;

/// New settings of a connection in use, until they're confirmed.
struct Trial {
    path: String,
    old: Settings,
    new: Settings,
    until: Instant,
}

#[derive(Default)]
pub struct Model {
    net: OnceCell<Option<Rc<Network>>>,
    live: Rc<Live>,
    /// Asking for the password of this network.
    asking: RefCell<Option<Vec<u8>>>,
    /// The form for hidden networks is open, with this kind of password.
    hidden: RefCell<Option<&'static str>>,
    /// The saved connection whose details are open.
    open: RefCell<Option<String>>,
    /// Its address, as edited.
    draft: RefCell<Option<Ipv4>>,
    /// … and what's wrong with it.
    wrong: RefCell<Option<&'static str>>,
    password: RefCell<Option<String>>,
    trial: RefCell<Option<Trial>>,
    /// A QR code that's shown: of which connection, and its text.
    code: RefCell<Option<(String, String)>>,
    /// The hotspot's password, looked up.
    hotspot_password: RefCell<Option<String>>,
    scanning: Cell<bool>,
}

impl Model {
    fn state(&self) -> State {
        self.net.get().and_then(|n| n.as_ref()).map(|n| n.state()).unwrap_or_default()
    }

    #[cfg(test)]
    pub fn state_now(&self) -> State {
        self.state()
    }

    /// Starts listening the first time.
    fn net(&self, app: &Rc<App>) -> Option<Rc<Network>> {
        self.net
            .get_or_init(|| {
                let conn = papershell_core::bus::system().inspect_err(|e| app.complain(&e.to_string())).ok()?;
                let n = Network::start(&conn);
                let live = Rc::downgrade(&self.live);
                n.connect(move |_| {
                    if let Some(l) = live.upgrade() {
                        l.refresh();
                    }
                });
                Some(n)
            })
            .clone()
    }

    /// The window closes: untested settings don't stay.
    pub fn restore(&self) {
        if let (Some(t), Some(Some(n))) = (self.trial.take(), self.net.get()) {
            n.restore_blocking(&t.path, t.old);
        }
    }
}

type Act = Rc<dyn Fn(&Rc<App>, &Rc<Network>)>;

/// Call `f` with the app and the network, then look again.
fn act(app: &Rc<App>, f: impl Fn(&Rc<App>, &Rc<Network>) + 'static) -> impl Fn() + 'static {
    let weak = Rc::downgrade(app);
    let f: Act = Rc::new(f);
    move || {
        let Some(a) = weak.upgrade() else { return };
        if let Some(n) = a.network.net(&a) {
            f(&a, &n);
        }
        a.network.live.refresh();
    }
}

fn buttons(list: Vec<gtk::Button>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    b.set_valign(gtk::Align::Center);
    for x in list {
        b.append(&x);
    }
    b
}

fn indented(w: gtk::Widget) -> gtk::Widget {
    w.add_css_class("set-sub");
    w
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    if app.network.net(app).is_none() {
        return vec![section("NETWORK", &[row("No system bus", "The network can't be reached.", &text("", "set-desc"))])];
    }
    let m = &app.network;
    scan(app);
    let weak = Rc::downgrade(app);
    let slot = |key: fn(&Model, &State) -> String, fill: fn(&Rc<App>, &State, &gtk::Box)| {
        let (w1, w2): (Weak<App>, Weak<App>) = (weak.clone(), weak.clone());
        m.live.slot(
            move || w1.upgrade().map(|a| key(&a.network, &a.network.state())).unwrap_or_default(),
            move |b| {
                if let Some(a) = w2.upgrade() {
                    fill(&a, &a.network.state(), b);
                }
            },
        )
    };

    // Sections come and go with the hardware; each is a slot of its own.
    // (The slot inside is empty; it only shows and hides the section.)
    let part = |title: &'static str, there: fn(&State) -> bool, rows: Vec<gtk::Widget>| {
        let s = section(title, &rows);
        let (w, sec) = (weak.clone(), s.downgrade());
        let wrap = m.live.slot(
            move || {
                let on = w.upgrade().is_some_and(|a| there(&a.network.state()));
                if let Some(s) = sec.upgrade() {
                    s.set_visible(on);
                }
                on.to_string()
            },
            |_| {},
        );
        s.append(&wrap);
        s
    };

    let trial = slot(
        |m, _| m.trial.borrow().as_ref().map(|t| left(t).to_string()).unwrap_or_default(),
        |a, _, b| question(a, b),
    );
    let trial = trial.downcast::<gtk::Box>().expect("slots are boxes");
    let a = Rc::downgrade(app);
    let shown = toggle(app.store.get().network.show_in_bar, move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::bool("network", "show_in_bar", v)]);
        }
    });
    let notify = |key: &'static str, on: bool| {
        let a = Rc::downgrade(app);
        toggle(on, move |v| {
            if let Some(a) = a.upgrade() {
                a.save(&[Change::bool("network", key, v)]);
            }
        })
    };
    let cfg = app.store.get().network;
    vec![
        trial,
        part("NETWORKMANAGER", |s| !s.running, vec![row("NetworkManager isn't running", "It manages the connections shown here.", &text("", "set-desc"))]),
        part(
            "WI-FI",
            |s| s.wifi.is_some(),
            vec![
                slot(|_, s| format!("{} {}", s.wifi_on, s.wifi_blocked), radio),
                slot(networks_key, networks),
                slot(|m, s| format!("{:?} {} {:?}", m.hidden.borrow(), s.wifi_on, hidden_failure(s)), hidden),
            ],
        ),
        part(
            "SAVED NETWORKS",
            |s| s.saved.iter().any(|c| c.kind == WIFI && !c.hotspot),
            vec![slot(|m, s| saved_key(m, s, WIFI), |a, s, b| saved(a, s, b, WIFI))],
        ),
        part(
            "WIRED",
            |s| s.saved.iter().any(|c| c.kind == WIRED),
            vec![slot(|m, s| saved_key(m, s, WIRED), |a, s, b| saved(a, s, b, WIRED))],
        ),
        part(
            "HOTSPOT",
            |s| s.wifi.is_some() && s.wifi_on,
            vec![
                slot(|m, s| format!("{:?} {:?} {:?}", s.hotspot.as_ref().map(|h| h.link), hotspot_failure(s), m.code.borrow()), hotspot_switch),
                slot(|m, s| format!("{:?} {:?}", s.hotspot.as_ref().map(|h| (&h.path, &h.hotspot)), m.hotspot_password.borrow()), hotspot_fields),
            ],
        ),
        part("VPN", |s| !s.vpns.is_empty(), vec![slot(|_, s| format!("{:?} {:?}", s.vpns, s.vpn_failed), vpns)]),
        section(
            "NOTIFICATIONS",
            &[
                row("Connection lost", "And when it's back. Not when you disconnect yourself.", &notify("notify_lost", cfg.notify_lost)),
                row("Connecting didn't work", "When the network panel is closed.", &notify("notify_failed", cfg.notify_failed)),
            ],
        ),
        section("IN THE BAR", &[row("Show the network", "", &shown)]),
    ]
}

/// Look for networks while the page is shown.
fn scan(app: &Rc<App>) {
    if app.network.scanning.replace(true) {
        return;
    }
    let weak = Rc::downgrade(app);
    let look = move || {
        let Some(a) = weak.upgrade() else { return false };
        if a.page() != Page::Network || !a.window.is_visible() {
            a.network.scanning.set(false);
            return false;
        }
        if let Some(Some(n)) = a.network.net.get() {
            n.scan();
        }
        true
    };
    let first = look.clone();
    glib::timeout_add_local_once(Duration::from_millis(300), move || {
        first();
    });
    glib::timeout_add_seconds_local(SCAN, move || if look() { glib::ControlFlow::Continue } else { glib::ControlFlow::Break });
}

// ───────────────────────────── Wi-Fi ─────────────────────────────

fn radio(app: &Rc<App>, st: &State, b: &gtk::Box) {
    let weak = Rc::downgrade(app);
    let t = toggle(st.wifi_on && !st.wifi_blocked, move |v| {
        if let Some(n) = weak.upgrade().and_then(|a| a.network.net(&a)) {
            n.set_wifi(v);
        }
    });
    let about = if st.wifi_blocked { "Switched off by a key or switch on the computer." } else { "" };
    t.set_sensitive(!st.wifi_blocked);
    b.append(&row("Wi-Fi", about, &t));
}

fn networks_key(m: &Model, st: &State) -> String {
    if !st.wifi_on {
        return String::new();
    }
    let failed = &st.failed;
    match m.asking.borrow().as_ref() {
        // Nothing moves while a password is typed.
        Some(ssid) if st.network(ssid).is_some_and(|n| n.link == Link::Disconnected) => format!("asking {ssid:?}"),
        _ => {
            let list: Vec<_> = st.networks.iter().map(|n| (&n.ssid, n.bars(), n.link, n.saved.is_some(), n.security)).collect();
            format!("{list:?} {failed:?}")
        }
    }
}

fn meter(bars: u32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("set-bars");
    b.set_valign(gtk::Align::Center);
    for i in 0..4 {
        let c = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        c.add_css_class("meter-cell");
        if i < bars {
            c.add_css_class("on");
        }
        b.append(&c);
    }
    b
}

fn security_name(s: Security) -> &'static str {
    match s {
        Security::Open => "Open",
        Security::Owe => "Encrypted, no password",
        Security::Wep => "WEP",
        Security::Psk => "WPA",
        Security::Sae => "WPA3",
        Security::Enterprise => "User name and password",
    }
}

fn networks(app: &Rc<App>, st: &State, b: &gtk::Box) {
    if !st.wifi_on {
        return;
    }
    if st.networks.is_empty() {
        b.append(&row("Looking for networks…", "", &text("", "set-desc")));
    }
    for n in &st.networks {
        let failed = st.failed.as_ref().filter(|(s, _)| *s == n.ssid).map(|(_, w)| w.clone());
        let mut about = vec![security_name(n.security).to_owned(), band(n.frequency).to_owned()];
        match n.link {
            Link::Connected => about.insert(0, "Connected".into()),
            Link::Connecting => about.insert(0, "Connecting…".into()),
            _ if n.saved.is_some() => about.insert(0, "Saved".into()),
            _ => {}
        }
        about.retain(|s| !s.is_empty());
        let right = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        right.append(&meter(n.bars()));
        if let Some(x) = control(app, n, failed.is_some()) {
            right.append(&x);
        }
        let r = row(&n.name, &failed.unwrap_or_else(|| about.join(" · ")), &right);
        b.append(&r);
        if app.network.asking.borrow().as_ref() == Some(&n.ssid) && n.link == Link::Disconnected {
            b.append(&password_row(app, n));
        }
    }
}

fn control(app: &Rc<App>, n: &Found, failed: bool) -> Option<gtk::Button> {
    let ssid = n.ssid.clone();
    Some(match n.link {
        Link::Connected => button("DISCONNECT", "btn-outline", act(app, |_, n| n.leave())),
        Link::Connecting => button("CANCEL", "btn-outline", act(app, |_, n| n.leave())),
        _ if n.security == Security::Enterprise && n.saved.is_none() => return None,
        _ if n.security.needs_password() && (n.saved.is_none() || failed) => button(
            "CONNECT",
            "btn-outline",
            act(app, move |a, n| {
                n.clear_failure();
                *a.network.asking.borrow_mut() = Some(ssid.clone());
            }),
        ),
        _ => button("CONNECT", "btn-outline", act(app, move |_, n| n.join(&ssid, None))),
    })
}

/// A password, with the buttons to use it.
fn password_entry(label: &str) -> gtk::Entry {
    let e = gtk::Entry::new();
    e.add_css_class("set-entry");
    e.set_visibility(false);
    e.set_input_purpose(gtk::InputPurpose::Password);
    e.set_hexpand(true);
    e.set_placeholder_text(Some("Password"));
    e.update_property(&[gtk::accessible::Property::Label(label)]);
    e
}

fn peek(e: &gtk::Entry) -> gtk::Button {
    let weak = e.downgrade();
    let b = button("SHOW", "btn-outline", move || {
        if let Some(e) = weak.upgrade() {
            e.set_visibility(!gtk::prelude::EntryExt::is_visible(&e));
        }
    });
    let l = b.child().and_downcast::<gtk::Label>();
    e.connect_visibility_notify(move |e| {
        if let Some(l) = &l {
            l.set_text(if gtk::prelude::EntryExt::is_visible(e) { "HIDE" } else { "SHOW" });
        }
    });
    b
}

fn password_row(app: &Rc<App>, n: &Found) -> gtk::Widget {
    let e = password_entry(&format!("Password for {}", n.name));
    let wrong = text("", "set-error");
    wrong.set_visible(false);
    let (ssid, security) = (n.ssid.clone(), n.security);
    let go = {
        let (e, wrong) = (e.downgrade(), wrong.downgrade());
        Rc::new(act(app, move |a, net| {
            let (Some(e), Some(wrong)) = (e.upgrade(), wrong.upgrade()) else { return };
            if let Some(why) = security.complain(&e.text()) {
                wrong.set_text(why);
                wrong.set_visible(true);
                e.grab_focus();
                return;
            }
            a.network.asking.take();
            net.join(&ssid, Some(&e.text()));
        }))
    };
    let g = go.clone();
    e.connect_activate(move |_| g());
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.append(&e);
    line.append(&peek(&e));
    line.append(&button("CANCEL", "btn-outline", act(app, |a, _| {
        a.network.asking.take();
    })));
    line.append(&button("CONNECT", "btn-solid", move || go()));
    let all = gtk::Box::new(gtk::Orientation::Vertical, 6);
    all.add_css_class("set-row");
    all.add_css_class("set-sub");
    all.append(&line);
    all.append(&wrong);
    let weak = e.downgrade();
    crate::widgets::later(move || {
        if let Some(e) = weak.upgrade() {
            e.grab_focus();
        }
    });
    all.upcast()
}

/// A failure of a network that isn't in the list.
fn hidden_failure(st: &State) -> Option<String> {
    let (ssid, why) = st.failed.as_ref()?;
    st.network(ssid).is_none().then(|| format!("{}: {why}", String::from_utf8_lossy(ssid)))
}

fn hidden(app: &Rc<App>, st: &State, b: &gtk::Box) {
    if !st.wifi_on {
        return;
    }
    let kind = *app.network.hidden.borrow();
    let about = hidden_failure(st).unwrap_or_else(|| "One that doesn't announce its name.".into());
    let Some(kind) = kind else {
        let open = button("ADD", "btn-outline", act(app, |a, n| {
            n.clear_failure();
            *a.network.hidden.borrow_mut() = Some("psk");
        }));
        b.append(&row("Hidden network", &about, &open));
        return;
    };
    let name = gtk::Entry::new();
    name.add_css_class("set-entry");
    name.set_placeholder_text(Some("Name"));
    name.set_hexpand(true);
    let password = password_entry("Password");
    let show = peek(&password);
    let security: Rc<Cell<Security>> = Rc::new(Cell::new(Security::Psk));
    let (s, p, w) = (security.clone(), password.downgrade(), show.downgrade());
    let pick = segmented(&choices(&[("psk", "WPA"), ("sae", "WPA3"), ("open", "OPEN")]), kind, move |v| {
        s.set(match v {
            "sae" => Security::Sae,
            "open" => Security::Open,
            _ => Security::Psk,
        });
        for x in [p.upgrade().map(|x| x.upcast::<gtk::Widget>()), w.upgrade().map(|x| x.upcast())].into_iter().flatten() {
            x.set_visible(v != "open");
        }
    });
    let wrong = text("", "set-error");
    wrong.set_visible(false);
    let go = {
        let (n, p, w) = (name.downgrade(), password.downgrade(), wrong.downgrade());
        Rc::new(act(app, move |a, net| {
            let (Some(n), Some(p), Some(w)) = (n.upgrade(), p.upgrade(), w.upgrade()) else { return };
            let name = n.text();
            let why = match name.len() {
                0 => Some("Enter the name of the network."),
                1..=32 => security.get().complain(&p.text()),
                _ => Some("The name of a network has at most 32 characters."),
            };
            if let Some(why) = why {
                w.set_text(why);
                w.set_visible(true);
                return;
            }
            a.network.hidden.take();
            net.join_hidden(&name, security.get(), &p.text());
        }))
    };
    let (g1, g2) = (go.clone(), go.clone());
    name.connect_activate(move |_| g1());
    password.connect_activate(move |_| g2());
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    line.append(&password);
    line.append(&show);
    let foot = buttons(vec![
        button("CANCEL", "btn-outline", act(app, |a, _| {
            a.network.hidden.take();
        })),
        button("CONNECT", "btn-solid", move || go()),
    ]);
    foot.set_halign(gtk::Align::End);
    let form = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    top.append(&name);
    top.append(&pick);
    form.append(&top);
    form.append(&line);
    form.append(&wrong);
    form.append(&foot);
    b.append(&wide_row("Hidden network", &about, &form));
    let weak = name.downgrade();
    crate::widgets::later(move || {
        if let Some(e) = weak.upgrade() {
            e.grab_focus();
        }
    });
}

// ───────────────────────────── Saved connections ─────────────────────────────

fn saved_key(m: &Model, st: &State, kind: &str) -> String {
    let list: Vec<_> = st.saved.iter().filter(|c| c.kind == kind && !c.hotspot).map(|c| (c, st.used_by(&c.path).is_some())).collect();
    let open = m.open.borrow().clone().filter(|p| list.iter().any(|(c, _)| c.path == *p));
    let detail = open.map(|p| {
        let profile = m.net.get().and_then(|n| n.as_ref()).and_then(|n| n.saved(&p)).and_then(|s| profile::read(&s));
        // Of the draft, only what decides which fields there are.
        let manual = m.draft.borrow().as_ref().map(|d| d.manual);
        (p, profile, manual, *m.wrong.borrow(), m.password.borrow().clone(), m.code.borrow().clone())
    });
    format!("{list:?} {detail:?}")
}

fn when(seconds: u64) -> String {
    if seconds == 0 {
        return "Never used".into();
    }
    glib::DateTime::from_unix_local(seconds as i64)
        .and_then(|d| d.format("Last used %-d %B %Y"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn saved(app: &Rc<App>, st: &State, b: &gtk::Box, kind: &str) {
    for c in st.saved.iter().filter(|c| c.kind == kind && !c.hotspot) {
        let used = st.used_by(&c.path).is_some();
        let open = app.network.open.borrow().as_ref() == Some(&c.path);
        let mut list = Vec::new();
        if kind == WIFI {
            let path = c.path.clone();
            list.push(button("FORGET", "btn-outline", act(app, move |_, n| n.forget(&path))));
        }
        let path = c.path.clone();
        list.push(button(if open { "CLOSE" } else { "DETAILS" }, "btn-outline", act(app, move |a, _| {
            let m = &a.network;
            *m.open.borrow_mut() = (!open).then(|| path.clone());
            m.draft.take();
            m.wrong.take();
            m.password.take();
            m.code.take();
        })));
        let mut about = vec![if used { "In use".to_owned() } else { when(c.last_used) }];
        if !c.autoconnect {
            about.push("only when asked".into());
        }
        b.append(&row(&c.name, &about.join(" · "), &buttons(list)));
        if open {
            details(app, c, b);
        }
    }
}

/// Change the open connection for good.
fn change(app: &Rc<App>, path: &str, f: impl Fn(&mut Profile)) {
    let Some(net) = app.network.net(app) else { return };
    let Some(s) = net.saved(path) else { return };
    let Some(mut p) = profile::read(&s) else { return };
    f(&mut p);
    let (new, weak, path) = (profile::write(&s, &p), Rc::downgrade(app), path.to_owned());
    glib::spawn_future_local(async move {
        if let (Err(e), Some(a)) = (net.change(&path, new, true).await, weak.upgrade()) {
            a.complain(&format!("That couldn't be saved: {e}"));
        }
    });
}

fn details(app: &Rc<App>, c: &Saved, b: &gtk::Box) {
    let Some(p) = app.network.net(app).and_then(|n| n.saved(&c.path)).and_then(|s| profile::read(&s)) else { return };
    let wifi = c.kind == WIFI;
    let set = |f: fn(&mut Profile, &str)| {
        let (weak, path) = (Rc::downgrade(app), c.path.clone());
        move |v: &str| {
            if let Some(a) = weak.upgrade() {
                change(&a, &path, |p| f(p, v));
            }
        }
    };
    let on_off = choices(&[("on", "ON"), ("off", "OFF")]);
    let auto = segmented(&on_off, if p.autoconnect { "on" } else { "off" }, set(|p, v| p.autoconnect = v == "on"));
    b.append(&indented(row("Connect by itself", "", &auto)));
    if wifi {
        let (weak, path) = (Rc::downgrade(app), c.path.clone());
        let priority = stepper(p.priority as i64, (-10, 100, 1), "", move |v| {
            if let Some(a) = weak.upgrade() {
                change(&a, &path, |p| p.priority = v as i32);
            }
        });
        b.append(&indented(row("Priority", "With several in range, the highest goes first.", &priority)));
        let mac = segmented(
            &choices(&[("real", "REAL"), ("random", "RANDOM")]),
            if p.random_mac { "random" } else { "real" },
            set(|p, v| p.random_mac = v == "random"),
        );
        b.append(&indented(row("Hardware address", "A random one can't be followed elsewhere. From the next time you connect.", &mac)));
        if p.has_password {
            let known = app.network.password.borrow().clone();
            let path = c.path.clone();
            let show = button(if known.is_some() { "HIDE" } else { "SHOW" }, "btn-outline", act(app, move |a, n| {
                if a.network.password.take().is_some() {
                    return;
                }
                let (weak, n, path) = (Rc::downgrade(a), n.clone(), path.clone());
                glib::spawn_future_local(async move {
                    let r = n.password(&path).await;
                    let Some(a) = weak.upgrade() else { return };
                    match r {
                        Ok(p) => *a.network.password.borrow_mut() = Some(p),
                        Err(e) => a.complain(&e),
                    }
                    a.network.live.refresh();
                });
            }));
            let right = gtk::Box::new(gtk::Orientation::Horizontal, 14);
            if let Some(k) = &known {
                let l = gtk::Label::new(Some(k));
                l.add_css_class("set-secret");
                l.set_selectable(true);
                right.append(&l);
            }
            right.append(&show);
            b.append(&indented(row("Password", "", &right)));
        }
        if p.has_password || p.open {
            let hidden = p.hidden;
            b.append(&indented(share(app, &c.path, &c.name, p.has_password, hidden)));
        }
    }
    let metered = segmented(
        &choices(&[("guess", "GUESS"), ("yes", "YES"), ("no", "NO")]),
        match p.metered {
            Metered::Guess => "guess",
            Metered::Yes => "yes",
            Metered::No => "no",
        },
        set(|p, v| {
            p.metered = match v {
                "yes" => Metered::Yes,
                "no" => Metered::No,
                _ => Metered::Guess,
            }
        }),
    );
    b.append(&indented(row("Metered", "Apps that ask use less data on it.", &metered)));
    b.append(&indented(address(app, c, &p)));
}

fn address(app: &Rc<App>, c: &Saved, p: &Profile) -> gtk::Widget {
    let d = app.network.draft.borrow().clone().unwrap_or_else(|| p.ipv4.clone());
    *app.network.draft.borrow_mut() = Some(d.clone());
    let form = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let weak = Rc::downgrade(app);
    let pick = segmented(
        &choices(&[("auto", "AUTOMATIC"), ("manual", "MANUAL")]),
        if d.manual { "manual" } else { "auto" },
        move |v| {
            if let Some(a) = weak.upgrade() {
                if let Some(d) = a.network.draft.borrow_mut().as_mut() {
                    d.manual = v == "manual";
                }
                a.network.wrong.take();
                a.network.live.refresh();
            }
        },
    );
    pick.set_halign(gtk::Align::Start);
    form.append(&pick);
    let grid = gtk::Grid::builder().column_spacing(16).row_spacing(8).build();
    let edit = |line: i32, label: &str, value: &str, hint: &str, f: fn(&mut Ipv4, &str)| {
        let l = mono(label);
        l.add_css_class("section-title");
        l.set_xalign(0.0);
        let e = gtk::Entry::new();
        e.add_css_class("set-entry");
        e.add_css_class("set-entry-mono");
        e.set_text(value);
        e.set_placeholder_text(Some(hint));
        e.set_hexpand(true);
        e.update_property(&[gtk::accessible::Property::Label(label)]);
        let weak = Rc::downgrade(app);
        e.connect_changed(move |e| {
            let Some(a) = weak.upgrade() else { return };
            if let Some(d) = a.network.draft.borrow_mut().as_mut() {
                f(d, &e.text());
            }
        });
        grid.attach(&l, 0, line, 1, 1);
        grid.attach(&e, 1, line, 1, 1);
    };
    if d.manual {
        edit(0, "ADDRESS", &d.address, "192.168.1.20/24", |d, v| d.address = v.trim().into());
        edit(1, "GATEWAY", &d.gateway, "192.168.1.1", |d, v| d.gateway = v.trim().into());
    }
    let hint = if d.manual { "1.1.1.1, 9.9.9.9" } else { "The network's own" };
    edit(2, "DNS", &d.dns.join(", "), hint, |d, v| d.dns = split_dns(v));
    form.append(&grid);
    if let Some(w) = *app.network.wrong.borrow() {
        form.append(&text(w, "set-error"));
    }
    let (path, path2) = (c.path.clone(), c.path.clone());
    let discard = button("DISCARD", "btn-outline", act(app, move |a, n| {
        let was = n.saved(&path2).and_then(|s| profile::read(&s)).map(|p| p.ipv4);
        *a.network.draft.borrow_mut() = was;
        a.network.wrong.take();
        // The fields are built from it.
        a.rebuild();
    }));
    let save = button("SAVE", "btn-solid", act(app, move |a, n| save_address(a, n, &path)));
    let foot = buttons(vec![discard, save]);
    foot.set_halign(gtk::Align::End);
    form.append(&foot);
    wide_row("Address", "New addresses of a connection in use are tried first, and taken back if you don't confirm them.", &form)
}

fn save_address(app: &Rc<App>, net: &Rc<Network>, path: &str) {
    let m = &app.network;
    let Some(d) = m.draft.borrow().clone() else { return };
    *m.wrong.borrow_mut() = d.complain();
    if m.wrong.borrow().is_some() || m.trial.borrow().is_some() {
        return;
    }
    let Some(old) = net.saved(path) else { return };
    let Some(mut p) = profile::read(&old).filter(|p| p.ipv4 != d) else { return };
    p.ipv4 = d;
    let new = profile::write(&old, &p);
    let used = net.state().used_by(path).is_some();
    let (net, weak, path) = (net.clone(), Rc::downgrade(app), path.to_owned());
    glib::spawn_future_local(async move {
        let mut r = net.change(&path, new.clone(), !used).await;
        if used && r.is_ok() {
            if let Some(a) = weak.upgrade() {
                start_trial(&a, Trial { path: path.clone(), old: old.clone(), new, until: Instant::now() + TRY });
            }
            r = net.reapply(&path).await;
        }
        let Some(a) = weak.upgrade() else { return };
        if let Err(e) = r {
            a.complain(&format!("That couldn't be saved: {e}"));
            if a.network.trial.borrow().is_some() {
                end_trial(&a, false);
            }
        }
        a.network.live.refresh();
    });
}

// ───────────────────────────── QR code, hotspot, VPN ─────────────────────────────

/// A row with the code others can join with.
fn share(app: &Rc<App>, path: &str, name: &str, password: bool, hidden: bool) -> gtk::Widget {
    let shown = app.network.code.borrow().as_ref().filter(|(p, _)| p == path).map(|(_, t)| t.clone());
    let (path, ssid) = (path.to_owned(), name.to_owned());
    let b = button(if shown.is_some() { "HIDE" } else { "SHOW" }, "btn-outline", act(app, move |a, n| {
        if a.network.code.borrow_mut().take().is_some_and(|(p, _)| p == path) {
            return;
        }
        let (weak, n, path, ssid) = (Rc::downgrade(a), n.clone(), path.clone(), ssid.clone());
        glib::spawn_future_local(async move {
            let r = if password { n.password(&path).await.map(Some) } else { Ok(None) };
            let Some(a) = weak.upgrade() else { return };
            match r {
                Ok(p) => *a.network.code.borrow_mut() = Some((path, qr::wifi(&ssid, p.as_deref(), hidden))),
                Err(e) => a.complain(&e),
            }
            a.network.live.refresh();
        });
    }));
    let about = "Scan it with a phone's camera to join.";
    match shown.and_then(|t| qr::Code::new(&t, 5, &format!("QR code to join {name}"))) {
        None => row("QR code", about, &b),
        Some(code) => {
            let v = gtk::Box::new(gtk::Orientation::Vertical, 12);
            v.append(&row("QR code", about, &b));
            code.set_margin_bottom(18);
            v.append(&code);
            v.upcast()
        }
    }
}

fn hotspot_failure(st: &State) -> Option<String> {
    let (ssid, why) = st.failed.as_ref()?;
    let own = st.hotspot.as_ref()?;
    (own.hotspot.name.as_bytes() == ssid.as_slice()).then(|| why.clone())
}

fn hotspot_switch(app: &Rc<App>, st: &State, b: &gtk::Box) {
    let link = st.hotspot.as_ref().map_or(Link::Disconnected, |h| h.link);
    let weak = Rc::downgrade(app);
    let t = toggle(link != Link::Disconnected, move |on| {
        if let Some(n) = weak.upgrade().and_then(|a| a.network.net(&a)) {
            if on { n.start_hotspot() } else { n.leave() }
        }
    });
    let about = match link {
        Link::Connecting => "Starting…".to_owned(),
        Link::Connected => "Others can join it now.".to_owned(),
        _ => hotspot_failure(st).unwrap_or_else(|| "Shares this computer's connection. While it's on, Wi-Fi can't be in another network.".into()),
    };
    b.append(&row("Hotspot", &about, &t));
    if let Some(h) = st.hotspot.as_ref().filter(|_| link == Link::Connected) {
        b.append(&share(app, &h.path, &h.hotspot.name, true, false));
    }
}

/// Save the hotspot. Says what's wrong, if something is.
fn set_hotspot(app: &Rc<App>, f: impl FnOnce(&mut Hotspot), password: Option<&str>) -> Result<(), String> {
    let Some(net) = app.network.net(app) else { return Ok(()) };
    let mut h = net.state().hotspot.map(|h| h.hotspot).unwrap_or_else(|| Hotspot { name: hotspot::default_name(), fast: false });
    f(&mut h);
    if let Some(why) = hotspot::complain(&h.name, password.unwrap_or("long enough")) {
        return Err(why.to_owned());
    }
    let (weak, password) = (Rc::downgrade(app), password.map(str::to_owned));
    glib::spawn_future_local(async move {
        let r = net.set_hotspot(&h, password.as_deref()).await;
        let Some(a) = weak.upgrade() else { return };
        a.network.code.take();
        if password.is_some() && a.network.hotspot_password.borrow().is_some() {
            *a.network.hotspot_password.borrow_mut() = password;
        }
        if let Err(e) = r {
            a.complain(&format!("That couldn't be saved: {e}"));
        }
        a.network.live.refresh();
    });
    Ok(())
}

fn hotspot_fields(app: &Rc<App>, st: &State, b: &gtk::Box) {
    let own = st.hotspot.as_ref();
    let now = own.map(|h| h.hotspot.clone()).unwrap_or_else(|| Hotspot { name: hotspot::default_name(), fast: false });
    let weak = Rc::downgrade(app);
    let name = field(&now.name, "", move |v| match weak.upgrade() {
        Some(a) => set_hotspot(&a, |h| h.name = v.trim().to_owned(), None),
        None => Ok(()),
    });
    name.set_width_request(280);
    b.append(&row("Name", "", &name));

    let known = app.network.hotspot_password.borrow().clone();
    let right = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    match (&known, own) {
        (Some(k), _) => {
            let weak = Rc::downgrade(app);
            let e = field(k, "", move |v| match weak.upgrade() {
                Some(a) => set_hotspot(&a, |_| {}, Some(v)),
                None => Ok(()),
            });
            e.set_width_request(200);
            right.append(&e);
            right.append(&button("HIDE", "btn-outline", act(app, |a, _| {
                a.network.hotspot_password.take();
            })));
        }
        (None, Some(h)) => {
            let path = h.path.clone();
            right.append(&button("SHOW", "btn-outline", act(app, move |a, n| {
                let (weak, n, path) = (Rc::downgrade(a), n.clone(), path.clone());
                glib::spawn_future_local(async move {
                    let r = n.password(&path).await;
                    let Some(a) = weak.upgrade() else { return };
                    match r {
                        Ok(p) => *a.network.hotspot_password.borrow_mut() = Some(p),
                        Err(e) => a.complain(&e),
                    }
                    a.network.live.refresh();
                });
            })));
        }
        (None, None) => {}
    }
    let about = if own.is_some() { "Show it to change it." } else { "Made up the first time you start it." };
    b.append(&row("Password", about, &right));

    let weak = Rc::downgrade(app);
    let band = segmented(&choices(&[("bg", "2.4 GHZ"), ("a", "5 GHZ")]), if now.fast { "a" } else { "bg" }, move |v| {
        if let Some(a) = weak.upgrade() {
            if let Err(e) = set_hotspot(&a, |h| h.fast = v == "a", None) {
                a.complain(&e);
            }
        }
    });
    b.append(&row("Band", "5 GHz is faster, but many cards can't open a network there.", &band));
}

fn vpns(app: &Rc<App>, st: &State, b: &gtk::Box) {
    for v in &st.vpns {
        let (weak, path) = (Rc::downgrade(app), v.path.clone());
        let on = toggle(v.link != Link::Disconnected, move |on| {
            if let Some(n) = weak.upgrade().and_then(|a| a.network.net(&a)) {
                n.set_vpn(&path, on);
            }
        });
        let failed = st.vpn_failed.as_ref().filter(|(p, _)| *p == v.path).map(|(_, w)| w.clone());
        let about = match v.link {
            Link::Connected => "Connected".to_owned(),
            Link::Connecting => "Connecting…".to_owned(),
            _ => failed.unwrap_or_default(),
        };
        b.append(&row(&v.name, &about, &on));
        // Only WireGuard can.
        if v.wireguard {
            let (weak, path) = (Rc::downgrade(app), v.path.clone());
            let auto = toggle(v.autoconnect, move |on| {
                if let Some(a) = weak.upgrade() {
                    change(&a, &path, |p| p.autoconnect = on);
                }
            });
            b.append(&indented(row("Connect by itself", "", &auto)));
        }
    }
}

// ───────────────────────────── Trying addresses ─────────────────────────────

fn left(t: &Trial) -> u64 {
    t.until.saturating_duration_since(Instant::now()).as_millis().div_ceil(1000) as u64
}

fn start_trial(app: &Rc<App>, t: Trial) {
    *app.network.trial.borrow_mut() = Some(t);
    let weak = Rc::downgrade(app);
    glib::timeout_add_local(Duration::from_millis(250), move || {
        let Some(a) = weak.upgrade() else { return glib::ControlFlow::Break };
        let left = a.network.trial.borrow().as_ref().map(left);
        match left {
            None => return glib::ControlFlow::Break,
            Some(0) => {
                end_trial(&a, false);
                return glib::ControlFlow::Break;
            }
            Some(_) => a.network.live.refresh(),
        }
        glib::ControlFlow::Continue
    });
    app.network.live.refresh();
    app.scroll_top();
}

fn end_trial(app: &Rc<App>, keep: bool) {
    let Some(t) = app.network.trial.take() else { return };
    app.network.live.refresh();
    let Some(net) = app.network.net(app) else { return };
    let weak = Rc::downgrade(app);
    glib::spawn_future_local(async move {
        let r = if keep {
            net.change(&t.path, t.new, true).await
        } else {
            match net.change(&t.path, t.old, true).await {
                Ok(()) => net.reapply(&t.path).await,
                e => e,
            }
        };
        let Some(a) = weak.upgrade() else { return };
        if let Err(e) = r {
            a.complain(&format!("That couldn't be {}: {e}", if keep { "saved" } else { "taken back" }));
        }
        if !keep {
            a.network.draft.take();
        }
        a.rebuild();
    });
}

fn question(app: &Rc<App>, b: &gtk::Box) {
    let Some(left) = app.network.trial.borrow().as_ref().map(left) else { return };
    let ask = buttons(vec![
        button("REVERT", "btn-outline", act(app, |a, _| end_trial(a, false))),
        button("KEEP", "btn-solid", act(app, |a, _| end_trial(a, true))),
    ]);
    let r = row("Keep these addresses?", &format!("Going back to the previous ones in {left} s."), &ask);
    r.add_css_class("set-trial");
    b.append(&r);
}
