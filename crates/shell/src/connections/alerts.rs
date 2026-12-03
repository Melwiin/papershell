//! Notifications about the network and Bluetooth: the connection was lost, a
//! battery is low, connecting didn't work.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib;
use papershell_core::bluetooth::{Bluetooth, Device, Kind, State as Bt};
use papershell_core::config::Config;
use papershell_core::controller;
use papershell_core::network::{Connectivity, Link, Network, State as Net};

use crate::notifications::model::{Action, Notification, Urgency, escape};

/// A hiccup isn't worth a word.
const SETTLE: Duration = Duration::from_secs(4);
/// PlayStation controllers don't tell BlueZ about their battery; asked now and then.
const CONTROLLERS: u32 = 60;

const CABLE: &str = "the cable";

pub const NETWORK: &str = "papershell:network";
pub const BLUETOOTH: &str = "papershell:bluetooth";

// ───────────────────────────── The connection ─────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Online {
    /// Connected, to what.
    Yes(String),
    /// … but a page wants something first.
    Portal(String),
    /// … but there's no internet.
    Nothing(String),
    No,
}

fn online(st: &Net) -> Online {
    let wifi = || {
        let up = st.wifi.as_ref().filter(|w| w.link == Link::Connected)?;
        // Our own network isn't a connection to anything.
        let own = st.hotspot.as_ref().is_some_and(|h| h.link == Link::Connected);
        up.active.as_ref().filter(|_| !own).map(|a| String::from_utf8_lossy(&a.ssid).into_owned())
    };
    let name = match st.cable().map(|_| CABLE.to_owned()).or_else(wifi) {
        Some(n) => n,
        None => return Online::No,
    };
    match st.connectivity {
        Connectivity::Portal => Online::Portal(name),
        Connectivity::None | Connectivity::Limited => Online::Nothing(name),
        _ => Online::Yes(name),
    }
}

/// Was it meant to go? (NMDeviceStateReason)
fn meant(why: u32) -> bool {
    // user, connection removed, sleeping, managed differently, new connection
    matches!(why, 36 | 37 | 39 | 2 | 3 | 60)
}

/// Says what changed: title and body.
#[derive(Default)]
struct Line {
    last: Option<Online>,
    /// It went on purpose, so its return is no news either.
    quiet: bool,
    /// It has been there: before that, waiting for it is just starting up.
    ever: bool,
}

impl Line {
    fn settled(&mut self, now: Online, on_purpose: bool) -> Option<(String, String)> {
        let last = self.last.replace(now.clone());
        if matches!(now, Online::No) && on_purpose {
            self.quiet = true;
            return None;
        }
        let up = |o: &Option<Online>| matches!(o, Some(Online::Yes(_)));
        match now {
            Online::Yes(n) => {
                let quiet = std::mem::take(&mut self.quiet) || !std::mem::replace(&mut self.ever, true);
                // Not the first time, not from one to another, not after a quiet time.
                (!up(&last) && !quiet).then(|| ("Connected again".into(), format!("Through {n}.")))
            }
            _ if last.is_none() || last == self.last => None,
            Online::No => Some(("Connection lost".into(), match last {
                Some(Online::Yes(n) | Online::Portal(n) | Online::Nothing(n)) => format!("{} is gone.", capital(&n)),
                _ => return None,
            })),
            Online::Nothing(n) => Some(("No internet".into(), format!("Connected through {n}, but nothing gets further."))),
            Online::Portal(n) => Some(("Sign-in needed".into(), format!("{} wants you to sign in first.", capital(&n)))),
        }
    }
}

fn capital(s: &str) -> String {
    if s == CABLE { "The cable".into() } else { s.to_owned() }
}

// ───────────────────────────── Batteries ─────────────────────────────

/// Warns once when a battery falls below the limit, and once more below half of it.
#[derive(Default)]
struct Batteries {
    /// The lowest level warned about, by device.
    warned: HashMap<String, u8>,
    looked: bool,
}

impl Batteries {
    /// (path, name, percent, kind)
    fn check(&mut self, all: &[(String, String, u8, Kind)], limit: u8) -> Vec<(String, String, u8, Kind)> {
        // Those that left start over.
        self.warned.retain(|p, _| all.iter().any(|(q, ..)| p == q));
        let mut out = Vec::new();
        for d @ (path, _, n, _) in all {
            let step = match *n {
                n if n <= limit / 2 => limit / 2,
                n if n <= limit => limit,
                _ => {
                    // Charged: warn again next time. (Not at once, they waver.)
                    if *n > limit.saturating_add(5) {
                        self.warned.remove(path);
                    }
                    continue;
                }
            };
            if self.warned.get(path).is_none_or(|w| step < *w) {
                self.warned.insert(path.clone(), step);
                out.push(d.clone());
            }
        }
        // What was connected before us was seen before us (a hot reload).
        if !std::mem::replace(&mut self.looked, true) {
            out.clear();
        }
        out
    }
}

fn levels(devices: &[Device], controllers: &[(String, u8)]) -> Vec<(String, String, u8, Kind)> {
    devices
        .iter()
        .filter(|d| d.connected)
        .filter_map(|d| {
            let own = || controllers.iter().find(|(mac, _)| mac.eq_ignore_ascii_case(&d.address)).map(|(_, n)| *n);
            Some((d.path.clone(), d.name.clone(), d.battery.or_else(own)?, d.kind))
        })
        .collect()
}

/// Bluetooth controllers that aren't charging.
fn controllers() -> Vec<(String, u8)> {
    controller::find()
        .into_iter()
        .filter(|c| c.bus == controller::Bus::Bluetooth)
        .filter_map(|c| Some((c.mac.clone(), c.battery().filter(|(_, charging)| !charging)?.0.min(100) as u8)))
        .collect()
}

// ───────────────────────────── Putting it together ─────────────────────────────

pub struct Surroundings {
    pub config: Box<dyn Fn() -> Config>,
    /// Is this panel open? ("network", "bluetooth")
    pub open: Box<dyn Fn(&str) -> bool>,
    pub tell: Box<dyn Fn(Notification)>,
}

pub struct Alerts {
    around: Surroundings,
    line: RefCell<Line>,
    round: Cell<u32>,
    /// The last time a device lost its connection, that was on purpose.
    on_purpose: Cell<bool>,
    batteries: RefCell<Batteries>,
    /// Failures already told.
    net_failed: RefCell<Option<(Vec<u8>, String)>>,
    vpn_failed: RefCell<Option<(String, String)>>,
    bt_failed: RefCell<Option<(String, String)>>,
    bt_problem: RefCell<Option<String>>,
}

pub fn note(app: &str, glyph: &str, panel: &str, tag: &str, title: &str, body: &str) -> Notification {
    Notification {
        app: app.into(),
        icon: format!("glyph:{glyph}"),
        title: title.into(),
        // Names come from others.
        body: escape(body),
        actions: vec![Action { id: panel.into(), label: "Open".into() }],
        tag: tag.into(),
        timeout: -1,
        ..Notification::default()
    }
}

impl Alerts {
    pub fn start(net: Option<&Rc<Network>>, bt: Option<&Rc<Bluetooth>>, around: Surroundings) -> Rc<Self> {
        let a = Rc::new(Alerts {
            around,
            line: RefCell::default(),
            round: Cell::new(0),
            on_purpose: Cell::new(false),
            batteries: RefCell::default(),
            net_failed: RefCell::default(),
            vpn_failed: RefCell::default(),
            bt_failed: RefCell::default(),
            bt_problem: RefCell::default(),
        });
        if let Some(net) = net {
            let w = Rc::downgrade(&a);
            net.connect_dropped(move |why| {
                if let Some(a) = w.upgrade() {
                    a.on_purpose.set(meant(why));
                }
            });
            let (w, n) = (Rc::downgrade(&a), Rc::downgrade(net));
            net.connect(move |st| {
                if let Some(a) = w.upgrade() {
                    a.network(&n, st);
                }
            });
        }
        if let Some(bt) = bt {
            let w = Rc::downgrade(&a);
            bt.connect(move |st| {
                if let Some(a) = w.upgrade() {
                    a.bluetooth(st);
                }
            });
            let (w, b) = (Rc::downgrade(&a), Rc::downgrade(bt));
            glib::timeout_add_seconds_local(CONTROLLERS, move || match (w.upgrade(), b.upgrade()) {
                (Some(a), Some(b)) => {
                    let st = b.state();
                    if st.devices.iter().any(|d| d.connected && d.battery.is_none() && d.kind == Kind::Gamepad) {
                        a.batteries(&st);
                    }
                    glib::ControlFlow::Continue
                }
                _ => glib::ControlFlow::Break,
            });
        }
        a
    }

    fn network(self: &Rc<Self>, net: &Weak<Network>, st: &Net) {
        // Wait until it has settled, then compare.
        if st.running {
            let now = online(st);
            if self.line.borrow().last.as_ref() != Some(&now) {
                let mine = self.round.get() + 1;
                self.round.set(mine);
                let (w, net) = (Rc::downgrade(self), net.clone());
                glib::timeout_add_local_once(SETTLE, move || {
                    let (Some(a), Some(n)) = (w.upgrade(), net.upgrade()) else { return };
                    if a.round.get() == mine {
                        a.settled(&n.state());
                    }
                });
            } else {
                // Back to where it was: nothing to say.
                self.round.set(self.round.get() + 1);
            }
        }

        let cfg = (self.around.config)().network;
        let open = (self.around.open)("network");
        let tell = |tag: &str, title: String, why: &str| {
            if cfg.notify_failed && !open {
                (self.around.tell)(note("Network", "\u{f1eb}", NETWORK, tag, &title, why));
            }
        };
        if fresh(&self.net_failed, &st.failed) {
            if let Some((ssid, why)) = &st.failed {
                tell("failed", format!("Couldn't connect to {}", String::from_utf8_lossy(ssid)), why);
            }
        }
        if fresh(&self.vpn_failed, &st.vpn_failed) {
            if let Some((path, why)) = &st.vpn_failed {
                let name = st.vpns.iter().find(|v| v.path == *path).map_or("VPN", |v| &v.name);
                tell("vpn", format!("Couldn't connect to {name}"), why);
            }
        }
    }

    fn settled(&self, st: &Net) {
        let now = online(st);
        // Switching the radio off, or over to the hotspot, doesn't give a reason.
        let wifi_gone = !st.wifi_on || st.hotspot.as_ref().is_some_and(|h| h.link != Link::Disconnected);
        let was_cable = match &self.line.borrow().last {
            Some(Online::Yes(n) | Online::Portal(n) | Online::Nothing(n)) => n == CABLE,
            _ => false,
        };
        let on_purpose = self.on_purpose.get() || wifi_gone && !was_cable;
        let said = self.line.borrow_mut().settled(now.clone(), on_purpose);
        if let Some((title, body)) = said.filter(|_| (self.around.config)().network.notify_lost) {
            let glyph = if matches!(now, Online::Yes(_)) { "\u{f1eb}" } else { "\u{f127}" };
            (self.around.tell)(note("Network", glyph, NETWORK, "line", &title, &body));
        }
    }

    fn bluetooth(&self, st: &Bt) {
        if st.on() {
            self.batteries(st);
        }
        let cfg = (self.around.config)().bluetooth;
        let open = (self.around.open)("bluetooth");
        let tell = |tag: &str, title: String, why: &str| {
            if cfg.notify_failed && !open {
                (self.around.tell)(note("Bluetooth", "\u{f294}", BLUETOOTH, tag, &title, why));
            }
        };
        if fresh(&self.bt_failed, &st.failed) {
            if let Some((path, why)) = &st.failed {
                let d = st.device(path);
                let verb = if d.is_some_and(|d| !d.paired) { "pair with" } else { "connect to" };
                tell("failed", format!("Couldn't {verb} {}", d.map_or("the device", |d| &d.name)), why);
            }
        }
        if fresh(&self.bt_problem, &st.problem) {
            if let Some(why) = &st.problem {
                tell("problem", "Bluetooth".into(), why);
            }
        }
    }

    fn batteries(&self, st: &Bt) {
        let cfg = (self.around.config)().bluetooth;
        let quiet_pads = st.devices.iter().any(|d| d.connected && d.battery.is_none() && d.kind == Kind::Gamepad);
        let pads = if quiet_pads { controllers() } else { Vec::new() };
        let low = self.batteries.borrow_mut().check(&levels(&st.devices, &pads), cfg.low_battery.min(100) as u8);
        for (path, name, n, kind) in low.into_iter().filter(|_| cfg.notify_battery) {
            let mut x = note(
                "Bluetooth",
                crate::bluetooth::glyph(kind),
                BLUETOOTH,
                &format!("battery {path}"),
                &format!("{name}: {n} % left"),
                "Its battery is running low.",
            );
            if n <= 5 {
                x.urgency = Urgency::Critical;
            }
            x.progress = Some(n as u32);
            (self.around.tell)(x);
        }
    }
}

/// Is this new (and something)? Remembers it.
fn fresh<T: Clone + PartialEq>(told: &RefCell<Option<T>>, now: &Option<T>) -> bool {
    if *told.borrow() == *now {
        return false;
    }
    *told.borrow_mut() = now.clone();
    now.is_some()
}

#[cfg(test)]
#[path = "../../../core/fake/bluez.rs"]
#[allow(dead_code, unused_imports)]
mod bluez;
#[cfg(test)]
#[path = "../../../core/fake/nm.rs"]
#[allow(dead_code, unused_imports)]
mod nm;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::sample;

    fn yes(n: &str) -> Online {
        Online::Yes(n.into())
    }

    #[test]
    fn levels_of_being_online() {
        let mut st = sample::net();
        assert_eq!(online(&st), Online::No);
        st.wired.push(sample::cable());
        assert_eq!(online(&st), yes("the cable"));
        st.connectivity = Connectivity::Limited;
        assert_eq!(online(&st), Online::Nothing("the cable".into()));
    }

    #[test]
    fn lost_and_back() {
        let mut l = Line::default();
        assert_eq!(l.settled(yes("Home"), false), None, "the first look is no news");
        assert_eq!(l.settled(yes("the cable"), false), None, "from one to another");
        assert_eq!(l.settled(Online::No, false).unwrap(), ("Connection lost".into(), "The cable is gone.".into()));
        assert_eq!(l.settled(yes("Home"), false).unwrap().0, "Connected again");
        // On purpose: neither going nor coming.
        assert_eq!(l.settled(Online::No, true), None);
        assert_eq!(l.settled(yes("Home"), false), None);
        assert_eq!(l.settled(Online::Nothing("Home".into()), false).unwrap().0, "No internet");
        assert_eq!(l.settled(Online::Nothing("Home".into()), false), None);
        assert_eq!(l.settled(Online::Portal("Home".into()), false).unwrap().0, "Sign-in needed");
        assert_eq!(l.settled(yes("Home"), false).unwrap().0, "Connected again");
        // Offline from the start, then online: that's how computers start.
        let mut l = Line::default();
        assert_eq!(l.settled(Online::No, false), None);
        assert_eq!(l.settled(yes("Home"), false), None);
        assert!(l.settled(Online::No, false).is_some());
        assert!(meant(39) && meant(37) && !meant(40) && !meant(8));
    }

    #[test]
    fn batteries() {
        let d = |n: u8| vec![("/a".to_owned(), "Phones".to_owned(), n, Kind::Headphones)];
        let mut b = Batteries::default();
        assert!(b.check(&d(15), 20).is_empty(), "known before we started");
        assert!(b.check(&d(14), 20).is_empty(), "still the same warning");
        assert_eq!(b.check(&d(9), 20).len(), 1, "half of it");
        assert!(b.check(&d(8), 20).is_empty());
        assert!(b.check(&d(22), 20).is_empty() && b.check(&d(19), 20).is_empty(), "wavering");
        assert!(b.check(&d(60), 20).is_empty());
        assert_eq!(b.check(&d(20), 20).len(), 1, "after charging");
        // Gone and back.
        assert!(b.check(&[], 20).is_empty());
        assert_eq!(b.check(&d(18), 20).len(), 1);
    }

    #[test]
    fn whose_battery() {
        let mut pad = sample::device("Pad", true, None);
        pad.address = "AA:BB".into();
        let all = [sample::device("Phones", true, Some(50)), sample::device("Off", false, Some(5)), pad];
        let l = levels(&all, &[("aa:bb".into(), 12)]);
        assert_eq!(l.iter().map(|(_, n, p, _)| (n.as_str(), *p)).collect::<Vec<_>>(), [("Phones", 50), ("Pad", 12)]);
    }

    #[test]
    fn told_once() {
        let told = RefCell::new(None);
        assert!(!fresh(&told, &None) && fresh(&told, &Some(1)) && !fresh(&told, &Some(1)) && fresh(&told, &Some(2)));
        assert!(!fresh(&told, &None::<i32>) && fresh(&told, &Some(2)));
    }

    /// Against the stand-ins, from the bus to the notification.
    #[test]
    fn end_to_end() {
        use bluez::{FakeBluez, Manner, until};
        use gtk::glib::prelude::ToVariant;
        let bus = nm::Bus::start();
        let (fake, blue) = (nm::FakeNm::start(&bus.connect()), FakeBluez::start(&bus.connect(), true));
        let (net, bt) = (Network::start(&bus.connect()), Bluetooth::start_with(&bus.connect(), || true, &["true"]));
        fake.access_point(1, "Home", 80, 5180, 0);
        fake.silent("Home");
        let phones = blue.device(1, "Phones", "audio-headset", true, None, Manner::Easy);
        let far = blue.device(2, "Pad", "input-gaming", true, None, Manner::Away);
        until("both", || net.state().networks.len() == 1 && bt.state().devices.len() == 2);

        let told: Rc<RefCell<Vec<Notification>>> = Rc::default();
        let open = Rc::new(Cell::new(false));
        let (t, o) = (told.clone(), open.clone());
        let _alerts = Alerts::start(Some(&net), Some(&bt), Surroundings {
            config: Box::new(Config::default),
            open: Box::new(move |_| o.get()),
            tell: Box::new(move |n| t.borrow_mut().push(n)),
        });
        let next = |what: &str| {
            until(what, || !told.borrow().is_empty());
            told.borrow_mut().remove(0)
        };
        until("the first look", {
            let end = std::time::Instant::now() + SETTLE + Duration::from_millis(300);
            move || std::time::Instant::now() > end
        });
        assert!(told.borrow().is_empty());

        // The cable is pulled, with Wi-Fi off at that.
        net.set_wifi(false);
        let cable = |state: u32, old: u32, why: u32| {
            let d = "org.freedesktop.NetworkManager.Device";
            fake.set(nm::CABLE, d, vec![("State", state.to_variant())]);
            fake.emit(nm::CABLE, d, "StateChanged", (state, old, why).to_variant());
        };
        cable(20, 100, 40);
        let n = next("lost");
        assert_eq!((n.title.as_str(), n.body.as_str(), n.app.as_str()), ("Connection lost", "The cable is gone.", "Network"));
        assert_eq!(n.actions[0].id, NETWORK);
        cable(100, 20, 0);
        assert_eq!(next("back").title, "Connected again");

        // Nobody is told twice, nor with the panel open.
        net.set_wifi(true);
        until("Wi-Fi", || net.state().wifi_on);
        net.join(b"Home", None);
        let n = next("failure");
        assert_eq!((n.title.as_str(), n.body.as_str()), ("Couldn't connect to Home", "The network didn't answer in time."));
        net.clear_failure();
        until("the attempt is forgotten", || net.state().networks[0].saved.is_none());
        open.set(true);
        net.join(b"Home", None);
        until("failing again", || net.state().failed.is_some());
        assert!(told.borrow().is_empty());
        open.set(false);

        bt.connect_device(&far);
        assert_eq!(next("no pad").title, "Couldn't connect to Pad");
        bt.connect_device(&phones);
        until("phones", || bt.state().connected() == 1);
        blue.battery(&phones, 18);
        let n = next("the battery");
        assert_eq!((n.title.as_str(), n.progress, n.urgency), ("Phones: 18 % left", Some(18), Urgency::Normal));
        blue.battery(&phones, 4);
        assert_eq!(next("nearly empty").urgency, Urgency::Critical);
        assert!(told.borrow().is_empty());
    }

    #[test]
    fn names_are_only_text() {
        let n = note("Network", "x", NETWORK, "line", "Connection lost", "<b>Evil</b> & co is gone.");
        assert_eq!(n.body, "&lt;b&gt;Evil&lt;/b&gt; &amp; co is gone.");
    }
}
