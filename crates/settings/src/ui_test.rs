//! Clicks through the real pages against a throwaway config:
//!
//!   d=$(mktemp -d); XDG_CONFIG_HOME=$d XDG_STATE_HOME=$d PAPERSHELL_SCREENS=$d/screens.json \
//!     cargo test -p papershell-settings -- --ignored
//!
//! Refuses to run without those, so it can't touch your settings.

#[path = "../../core/fake/bluez.rs"]
#[allow(dead_code, unused_imports)]
mod bluez;
#[path = "../../core/fake/udisks.rs"]
#[allow(dead_code, unused_imports)]
mod udisks;
#[path = "../../core/fake/nm.rs"]
#[allow(dead_code, unused_imports)]
mod nm;

use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use papershell_core::config::{self, Config};
use papershell_core::displays::{Active, Mode, Monitor, Rotation, Screen, Setup, profiles, server};

use crate::app::App;
use crate::pages::Page;

fn walk(w: &gtk::Widget, f: &mut dyn FnMut(&gtk::Widget)) {
    f(w);
    let mut c = w.first_child();
    while let Some(x) = c {
        walk(&x, f);
        c = x.next_sibling();
    }
}

fn find<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>, want: impl Fn(&T) -> bool) -> Vec<T> {
    let mut v = Vec::new();
    walk(root.upcast_ref(), &mut |w| {
        if let Some(x) = w.downcast_ref::<T>().filter(|x| want(x)) {
            v.push(x.clone());
        }
    });
    v
}

fn texts(w: &impl IsA<gtk::Widget>) -> String {
    find::<gtk::Label>(w, |_| true).iter().map(|l| l.text().to_string()).collect::<Vec<_>>().join("|")
}

/// The row (or card) with this title.
fn row(app: &App, title: &str) -> gtk::Widget {
    let rows = find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-row") && texts(w).split('|').next() == Some(title));
    assert_eq!(rows.len(), 1, "row {title:?}");
    rows[0].clone()
}

fn click(root: &impl IsA<gtk::Widget>, label: &str) {
    let b = find::<gtk::Button>(root, |b| texts(b) == label);
    assert!(!b.is_empty(), "button {label:?} in {}", texts(root));
    assert!(b[0].is_sensitive(), "{label:?} is disabled");
    b[0].emit_clicked();
    settle();
}

fn type_in(e: &gtk::Entry, text: &str) {
    e.set_text(text);
    e.emit_activate();
    settle();
}

fn settle() {
    let end = Instant::now() + Duration::from_millis(350);
    while Instant::now() < end {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

// ───────────────────────────── Simulated screens ─────────────────────────────

/// Two identical 2560×1440 screens, the main one on the right.
fn simulate_screens() {
    let m = |w, h, hz| Mode::new(w, h, hz);
    let modes = vec![m(2560, 1440, 60.0), m(2560, 1440, 144.0), m(1920, 1080, 60.0), m(1920, 1080, 120.0)];
    let screen = |connector: &str, socket: &str, x, primary| Screen {
        connector: connector.into(),
        socket: socket.into(),
        monitor: Monitor { vendor: "HKC".into(), product: 1, serial: "1".into(), name: "27E6QC".into() },
        modes: modes.clone(),
        native: Some((2560, 1440)),
        primary,
        active: Some(Active { mode: modes[1], x, y: 0, rotation: Default::default(), scaled: false }),
    };
    let setup = Setup {
        screens: vec![screen("DP-0", "a", 2560, true), screen("DP-2", "b", 0, false)],
        stale: vec![],
        sockets: vec![],
        max_active: 4,
        max_size: (32767, 32767),
    };
    let path = server::simulated().unwrap();
    std::fs::write(path, serde_json::to_string(&setup).unwrap()).unwrap();
}

fn screens() -> Vec<Screen> {
    server::read().unwrap().screens
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        settle();
    }
    settle();
}

fn displays(app: &std::rc::Rc<App>) {
    app.go(Page::Displays);
    settle();
    let bar = || texts(&app.window);
    assert!(!bar().contains("APPLY"), "nothing to apply yet");

    // Only the right one: a draft, nothing happens yet.
    click(&row(app, "Use them to"), "ONLY 一");
    assert!(bar().contains("Not applied yet"));
    assert!(screens()[1].active.is_some());
    click(&app.window, "DISCARD");
    assert!(!bar().contains("APPLY"));

    // Apply, then let it go back.
    click(&row(app, "Use them to"), "ONLY 一");
    click(&app.window, "APPLY");
    wait_for("the try", || bar().contains("Keep these changes?"));
    assert_eq!(screens()[1].active, None);
    assert_eq!(screens()[0].active.unwrap().x, 0);
    click(&app.window, "REVERT");
    wait_for("the revert", || !bar().contains("Keep these changes?"));
    assert_eq!((screens()[0].active.unwrap().x, screens()[1].active.unwrap().x), (2560, 0));

    // Resolution, rate and rotation of the left one; then keep it.
    click(&row(app, "Screen"), "二");
    click(&row(app, "Resolution"), "1920 × 1080");
    click(&row(app, "Refresh rate"), "60 Hz");
    click(&row(app, "Rotation"), "LEFT");
    click(&row(app, "Main screen"), "MAKE MAIN");
    click(&app.window, "APPLY");
    wait_for("the try", || bar().contains("Keep these changes?"));
    click(&app.window, "KEEP");
    wait_for("keeping", || !bar().contains("Keep these changes?"));
    let s = screens();
    let left = s[1].active.unwrap();
    assert_eq!((left.mode, left.rotation, left.x), (Mode::new(1920, 1080, 60.0), Rotation::Left, 0));
    assert_eq!(s[0].active.unwrap().x, 1080, "the neighbour moved up");
    assert!(s[1].primary && !s[0].primary);
    let f = profiles::load().unwrap();
    assert_eq!(f.profiles.len(), 1);
    assert!(texts(&app.window).contains("In use"));

    // Duplicate, off, and the last screen can't go off.
    click(&row(app, "Use them to"), "DUPLICATE");
    assert!(!row(app, "Resolution").is_ancestor(&app.window) || texts(&row(app, "Resolution")).contains("share"));
    click(&row(app, "Use them to"), "EXTEND");
    click(&row(app, "Screen"), "一");
    click(&row(app, "Use this screen"), "OFF");
    click(&row(app, "Screen"), "二");
    assert!(texts(&row(app, "Use this screen")).contains("stays on"));
    click(&app.window, "DISCARD");

    // Names and profiles.
    let name = || find::<gtk::Entry>(&row(app, "Name"), |_| true)[0].clone();
    click(&row(app, "Screen"), "一");
    type_in(&name(), "Right");
    wait_for("the name", || profiles::load().unwrap().names.len() == 1);
    wait_for("the title", || texts(&app.window).contains("RIGHT"));
    let add = || find::<gtk::Entry>(&row(app, "Save the current layout as a profile"), |_| true)[0].clone();
    type_in(&add(), "Second");
    wait_for("saving", || profiles::load().unwrap().profiles.len() == 2);
    let old = profiles::load().unwrap().profiles[1].name.clone();
    let field = find::<gtk::Entry>(&app.window, |e| e.text() == old);
    type_in(&field[0], "Renamed");
    wait_for("renaming", || profiles::load().unwrap().profiles.iter().any(|p| p.name == "Renamed"));
    settle();
    let del = find::<gtk::Button>(&app.window, |b| texts(b) == "\u{f00d}");
    del[0].emit_clicked();
    wait_for("deleting", || profiles::load().unwrap().profiles.len() == 1);
}

/// Pictures of the pages, with PAPERSHELL_SHOTS=DIR.
fn shot(app: &App, name: &str) {
    let Some(dir) = std::env::var_os("PAPERSHELL_SHOTS") else { return };
    app.window.set_default_size(1080, 1300);
    app.window.present();
    settle();
    settle();
    let child = app.window.child().expect("child");
    let paintable = gtk::WidgetPaintable::new(Some(&child));
    let snap = gtk::Snapshot::new();
    paintable.snapshot(&snap, child.width() as f64, child.height() as f64);
    let Some(node) = snap.to_node() else { return };
    let texture = app.window.renderer().expect("renderer").render_texture(&node, None);
    texture.save_to_png(std::path::Path::new(&dir).join(format!("{name}.png"))).expect("png");
    app.window.set_visible(false);
    settle();
}

/// Whether there's a visible row with this title.
fn has_row(app: &App, title: &str) -> bool {
    !find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-row") && texts(w).split('|').next() == Some(title)).is_empty()
}

fn network(app: &std::rc::Rc<App>, fake: &std::rc::Rc<nm::FakeNm>) {
    use papershell_core::network::profile;
    fake.access_point(1, "Northwind", 92, 5180, 0x588);
    fake.access_point(2, "Blue Door", 64, 5200, 0x488);
    fake.access_point(3, "eduroam", 58, 5220, 0x288);
    fake.password("Northwind", "paper and ink");
    fake.password("Blue Door", "open sesame");
    let saved = fake.remember("Northwind", Some("paper and ink"));
    let cable = fake.cable();
    let read = |p: &str| profile::read(&fake.saved.borrow()[p]).unwrap();
    app.go(Page::Network);
    wait_for("networks", || has_row(app, "Blue Door") && has_row(app, "Wired connection 1"));
    assert!(texts(&row(app, "eduroam")).contains("User name"));
    assert!(find::<gtk::Button>(&row(app, "eduroam"), |_| true).is_empty());

    click(&row(app, "Connection lost"), "OFF");
    click(&row(app, "Connecting didn't work"), "OFF");
    assert!(!file().network.notify_lost && !file().network.notify_failed);
    settle();
    click(&row(app, "Show the network"), "OFF");
    assert!(!file().network.show_in_bar);
    click(&row(app, "Show the network"), "ON");
    settle();

    // A known one, a new one. ("Northwind" is listed twice: in range, and saved.)
    let here = |name: &str| {
        let all = find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-row") && texts(w).split('|').next() == Some(name));
        all.into_iter().find(|w| texts(w).contains("CONNECT") || texts(w).contains("CANCEL")).expect("in range")
    };
    click(&here("Northwind"), "CONNECT");
    wait_for("Northwind", || texts(&here("Northwind")).contains("Connected"));
    click(&here("Northwind"), "DISCONNECT");
    wait_for("leaving", || !texts(&here("Northwind")).contains("Connected"));
    click(&here("Blue Door"), "CONNECT");
    let pw = || find::<gtk::Entry>(&app.window, |e| e.placeholder_text().as_deref() == Some("Password"));
    wait_for("the field", || pw().len() == 1);
    shot(app, "set-network-password");
    type_in(&pw()[0], "");
    assert!(texts(&app.window).contains("Enter the password."));
    pw()[0].set_text("open sesame");
    // New strengths don't disturb it.
    fake.access_point(4, "Late", 20, 2412, 0x188);
    settle();
    assert_eq!(pw()[0].text(), "open sesame");
    pw()[0].emit_activate();
    wait_for("Blue Door", || fake.saved.borrow().len() == 3 && texts(&app.window).contains("Connected · WPA3"));
    assert!(pw().is_empty());

    // A hidden one.
    fake.password("Cellar", "down there");
    click(&row(app, "Hidden network"), "ADD");
    click(&row(app, "Hidden network"), "CONNECT");
    assert!(texts(&row(app, "Hidden network")).contains("Enter the name"));
    let e = find::<gtk::Entry>(&row(app, "Hidden network"), |_| true);
    e[0].set_text("Cellar");
    type_in(&e[1], "down there");
    wait_for("Cellar", || has_row(app, "Cellar") && texts(&row(app, "Cellar")).contains("In use"));

    // Details of a saved one. Only Blue Door is in range and saved and unused: take Cellar.
    click(&row(app, "Cellar"), "DETAILS");
    let cellar = || fake.saved.borrow().iter().find(|(_, s)| s.get("802-11-wireless").is_some_and(|w| w.contains_key("hidden"))).map(|(p, _)| p.clone()).unwrap();
    click(&row(app, "Connect by itself"), "OFF");
    wait_for("saving", || !read(&cellar()).autoconnect);
    wait_for("showing", || texts(&row(app, "Cellar")).contains("only when asked"));
    click(&row(app, "Priority"), "+");
    wait_for("priority", || read(&cellar()).priority == 1);
    click(&row(app, "Metered"), "YES");
    click(&row(app, "Hardware address"), "RANDOM");
    wait_for("both", || read(&cellar()).metered == profile::Metered::Yes && read(&cellar()).random_mac);
    // (The hotspot has a password, too.)
    let sub = |title: &str| {
        let all = find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-sub") && texts(w).split('|').next() == Some(title));
        assert_eq!(all.len(), 1, "{title}");
        all[0].clone()
    };
    click(&sub("Password"), "SHOW");
    wait_for("the password", || texts(&sub("Password")).contains("down there"));
    shot(app, "set-network-details");
    click(&sub("Password"), "HIDE");
    wait_for("hidden", || !texts(&app.window).contains("down there"));
    assert!(saved != cellar());
    click(&row(app, "Cellar"), "FORGET");
    wait_for("forgotten", || !has_row(app, "Cellar") && !has_row(app, "Priority"));

    // The cable: checked, tried, taken back, kept.
    click(&row(app, "Wired connection 1"), "DETAILS");
    assert!(!has_row(app, "Priority") && find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-sub") && texts(w).starts_with("Password")).is_empty());
    click(&row(app, "Address"), "MANUAL");
    wait_for("the fields", || find::<gtk::Entry>(&row(app, "Address"), |_| true).len() == 3);
    let fields = || find::<gtk::Entry>(&row(app, "Address"), |_| true);
    fields()[0].set_text("10.0.0.999");
    click(&row(app, "Address"), "SAVE");
    assert!(texts(&row(app, "Address")).contains("looks like 192.168.1.20/24") && fake.updates.borrow().iter().all(|(p, _)| *p != cable));
    assert_eq!(fields()[0].text(), "10.0.0.999");
    fields()[0].set_text("10.0.0.9/16");
    fields()[1].set_text("10.0.0.1");
    fields()[2].set_text("1.1.1.1, 9.9.9.9");
    click(&row(app, "Address"), "SAVE");
    wait_for("the question", || has_row(app, "Keep these addresses?"));
    shot(app, "set-network-trial");
    // Not for good yet, and started anew.
    assert_eq!(fake.updates.borrow().last(), Some(&(cable.clone(), 2)));
    assert_eq!(fake.started.borrow().last(), Some(&cable));
    assert!(read(&cable).ipv4.manual);
    click(&app.window, "REVERT");
    wait_for("the old one", || !read(&cable).ipv4.manual && fake.updates.borrow().last() == Some(&(cable.clone(), 1)));
    assert_eq!(fake.started.borrow().iter().filter(|p| **p == cable).count(), 2);
    assert!(!has_row(app, "Keep these addresses?"));

    click(&row(app, "Address"), "MANUAL");
    wait_for("the fields", || fields().len() == 3);
    fields()[0].set_text("10.0.0.9/16");
    click(&row(app, "Address"), "SAVE");
    wait_for("the question", || has_row(app, "Keep these addresses?"));
    click(&app.window, "KEEP");
    wait_for("keeping", || fake.updates.borrow().last() == Some(&(cable.clone(), 1)));
    assert!(read(&cable).ipv4.manual);

    // A QR code for a saved network.
    let details = || find::<gtk::Button>(&app.window, |b| texts(b) == "DETAILS");
    details()[0].emit_clicked();
    settle();
    let codes = || find::<gtk::Widget>(&app.window, |w| w.is::<papershell_core::qr::Code>()).len();
    click(&row(app, "QR code"), "SHOW");
    wait_for("the code", || codes() == 1);
    shot(app, "set-network-qr");
    click(&row(app, "QR code"), "HIDE");
    wait_for("no code", || codes() == 0);
    click(&app.window, "CLOSE");

    // The hotspot: set up before it's ever started, then started.
    assert!(texts(&row(app, "Band")).contains("5 GHZ"));
    let name = || find::<gtk::Entry>(&row(app, "Name"), |_| true)[0].clone();
    type_in(&name(), "  ");
    assert!(name().has_css_class("bad"));
    type_in(&name(), "paper");
    wait_for("the hotspot", || app.network.state_now().hotspot.is_some_and(|h| h.hotspot.name == "paper"));
    assert!(!has_row(app, "paper"), "it isn't a network to join");
    let pass = || row(app, "Password");
    click(&pass(), "SHOW");
    wait_for("its password", || !find::<gtk::Entry>(&pass(), |_| true).is_empty());
    let e = find::<gtk::Entry>(&pass(), |_| true)[0].clone();
    assert_eq!(e.text().len(), 12);
    type_in(&e, "short");
    assert!(e.has_css_class("bad"));
    type_in(&e, "ink and paper");
    let psk = || {
        let h = app.network.state_now().hotspot.unwrap().path;
        papershell_core::bus::get::<String>(&fake.saved.borrow()[&h]["802-11-wireless-security"], "psk").unwrap()
    };
    wait_for("the new one", || psk() == "ink and paper");
    click(&row(app, "Band"), "5 GHZ");
    wait_for("the band", || app.network.state_now().hotspot.unwrap().hotspot.fast);
    assert_eq!(psk(), "ink and paper");
    click(&row(app, "Hotspot"), "ON");
    wait_for("running", || texts(&row(app, "Hotspot")).contains("Others can join"));
    click(&row(app, "QR code"), "SHOW");
    wait_for("its code", || codes() == 1);
    shot(app, "set-network-hotspot");
    click(&row(app, "Hotspot"), "OFF");
    wait_for("closed", || texts(&row(app, "Hotspot")).contains("Shares this"));

    // VPNs.
    assert!(!has_row(app, "Office"));
    fake.vpn("Office", false);
    fake.vpn("Club", true);
    wait_for("the VPNs", || has_row(app, "Office") && has_row(app, "Club"));
    click(&row(app, "Office"), "ON");
    wait_for("connected", || texts(&row(app, "Office")).contains("Connected"));
    click(&row(app, "Office"), "OFF");
    click(&row(app, "Club"), "ON");
    wait_for("failure", || texts(&row(app, "Club")).contains("isn't stored"));

    click(&row(app, "Wi-Fi"), "OFF");
    wait_for("off", || !has_row(app, "Hidden network"));
    click(&row(app, "Wi-Fi"), "ON");
    wait_for("on", || has_row(app, "Hidden network"));
}

fn bluetooth(app: &std::rc::Rc<App>, fake: &std::rc::Rc<bluez::FakeBluez>) {
    use bluez::Manner;
    use papershell_core::bluetooth::model::{ADAPTER, DEVICE};
    let phones = fake.device(1, "Headphones", "audio-headset", true, None, Manner::Easy);
    let pad = fake.device(2, "Pad", "input-gaming", true, None, Manner::Away);
    app.go(Page::Bluetooth);
    wait_for("devices", || has_row(app, "Headphones") && has_row(app, "Pad"));
    click(&row(app, "When the computer starts"), "AS IT WAS");
    click(&row(app, "Low battery"), "OFF");
    click(&row(app, "Low means"), "+");
    click(&row(app, "Connecting didn't work"), "OFF");
    let c = file().bluetooth;
    assert_eq!((c.notify_battery, c.low_battery, c.notify_failed), (false, 25, false));
    settle();
    click(&row(app, "Show Bluetooth"), "OFF");
    settle();
    click(&row(app, "Show how many devices are connected"), "OFF");
    let c = file().bluetooth;
    assert_eq!((c.start.as_str(), c.show_in_bar, c.show_count), ("last", false, false));
    settle();

    click(&row(app, "Visible to others"), "ON");
    wait_for("visible", || fake.get::<bool>(bluez::HCI, ADAPTER, "Discoverable") == Some(true));
    let e = find::<gtk::Entry>(&app.window, |e| e.text() == "desk");
    type_in(&e[0], "paper desk");
    wait_for("the name", || fake.get::<String>(bluez::HCI, ADAPTER, "Alias").as_deref() == Some("paper desk"));

    click(&row(app, "Headphones"), "CONNECT");
    wait_for("connected", || texts(&row(app, "Headphones")).contains("Connected"));
    fake.battery(&phones, 64);
    wait_for("battery", || texts(&row(app, "Headphones")).contains("Battery 64 %"));
    click(&row(app, "Pad"), "CONNECT");
    wait_for("failure", || texts(&row(app, "Pad")).contains("Out of reach"));
    click(&row(app, "Headphones"), "DETAILS");
    click(&row(app, "Connect by itself"), "OFF");
    wait_for("trust", || fake.get::<bool>(&phones, DEVICE, "Trusted") == Some(false));
    shot(app, "set-bluetooth");
    let e = find::<gtk::Entry>(&app.window, |e| e.text() == "Headphones");
    type_in(&e[0], "My phones");
    wait_for("the name", || has_row(app, "My phones"));
    click(&row(app, "Pad"), "DETAILS");
    wait_for("one at a time", || find::<gtk::Button>(&app.window, |b| texts(b) == "FORGET").len() == 1);
    click(&row(app, "Forget this device"), "FORGET");
    wait_for("forgotten", || fake.tree.borrow().get(&pad).is_none() && !has_row(app, "Pad"));

    click(&row(app, "Add a device"), "ADD DEVICE");
    wait_for("looking", || fake.get::<bool>(bluez::HCI, ADAPTER, "Discovering") == Some(true));
    fake.device(3, "Speaker", "audio-card", false, Some(-40), Manner::Easy);
    wait_for("found", || has_row(app, "Speaker"));
    click(&row(app, "Speaker"), "PAIR");
    wait_for("paired", || texts(&row(app, "Speaker")).contains("Connected"));
    // Leaving the page stops the search.
    app.go(Page::About);
    wait_for("not looking", || fake.get::<bool>(bluez::HCI, ADAPTER, "Discovering") == Some(false));
    app.go(Page::Bluetooth);
    click(&row(app, "Bluetooth"), "OFF");
    wait_for("off", || has_row(app, "Bluetooth is off") && !has_row(app, "Name"));
}

fn storage(app: &std::rc::Rc<App>, fake: &std::rc::Rc<udisks::FakeUdisks>) {
    app.go(Page::Storage);
    wait_for("looking", || texts(&app.window).contains("drives"));
    let s = udisks::sample(fake);
    wait_for("the drives", || has_row(app, "Big2") && has_row(app, "Games") && has_row(app, "STICK"));
    // By drive, with its health.
    for t in ["KINGSTON SA400M8240G", "FAILING", "HEALTHY", "7 % worn", "Copy what matters"] {
        wait_for(t, || texts(&app.window).contains(t));
    }
    assert!(texts(&row(app, "Big2")).contains("NTFS · 1.0 TB · Not mounted"));
    assert!(texts(&row(app, "499 GB volume")).contains("NTFS · Probably Windows"));
    // The system's own are hidden, and can't be touched.
    assert!(!has_row(app, "endeavouros"));
    click(&row(app, "Show system partitions"), "ON");
    wait_for("them", || has_row(app, "endeavouros"));
    assert!(texts(&row(app, "endeavouros")).contains("Btrfs") && find::<gtk::Button>(&row(app, "endeavouros"), |_| true).is_empty());
    assert!(texts(&row(app, "WINBOOT")).contains("Starts the computer"));
    click(&row(app, "Show system partitions"), "OFF");
    wait_for("hidden", || !has_row(app, "endeavouros"));

    click(&row(app, "Games"), "MOUNT");
    wait_for("mounted", || texts(&row(app, "Games")).contains("/run/media/me/Games"));
    wait_for("its space", || texts(&app.window).contains("FREE OF"));
    // A damaged one: the reason, and to read it at least.
    fake.broken(&s.data, "Failed", "volume is dirty and \"force\" flag is not set!");
    click(&row(app, "Big2"), "MOUNT");
    wait_for("failure", || texts(&app.window).contains("It wasn't shut down cleanly."));
    shot(app, "set-storage");
    click(&row(app, "Big2"), "READ-ONLY");
    wait_for("to read", || texts(&row(app, "Big2")).contains("read-only"));
    // Windows offers reading from the start.
    click(&row(app, "499 GB volume"), "READ-ONLY");
    wait_for("Windows", || texts(&row(app, "499 GB volume")).contains("read-only"));
    assert!(fake.mounted.borrow().iter().any(|(p, o)| *p == s.windows && o == "ro"));
    shot(app, "set-storage-2");
    // At startup: through the helper (a made-up one, which writes the list).
    assert!(has_row(app, "Has to be set up once"));
    let dir = fake.dir.clone();
    let helper = dir.join("papershell-drives");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >> {0}/asked\n[ \"$2\" = uuid-sda3 ] && {{ echo 'papershell-drives: no luck' >&2; exit 1; }}\n\
         [ \"$3\" = off ] && {{ : > {0}/list; exit 0; }}\n\
         ro=false; [ \"$3\" = ro ] && ro=true\nprintf '[[drive]]\\nuuid = \"%s\"\\nuser = \"me\"\\nread_only = %s\\n' \"$2\" $ro > {0}/list\n\
         printf '{{\"drives\":[{{\"uuid\":\"%s\",\"name\":\"\",\"result\":\"read-only\",\"why\":\"It was not shut down cleanly.\"}}]}}' \"$2\" > {0}/report\n",
        dir.display()
    );
    std::fs::write(&helper, script).unwrap();
    std::fs::set_permissions(&helper, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    app.go(Page::About);
    app.go(Page::Storage);
    settle();
    assert!(!has_row(app, "Has to be set up once"));
    let startup = || find::<gtk::Widget>(&app.window, |w| w.has_css_class("set-sub") && texts(w).starts_with("Mount at startup"));
    // Windows, Games, Big2, STICK; the system's have none.
    wait_for("the switches", || startup().len() == 4);
    let on = |i: usize| find::<gtk::Button>(&startup()[i], |b| b.has_css_class("selected")).iter().map(texts).collect::<String>();
    assert!(!texts(&startup()[0]).contains("|ON"), "Windows only to read: {}", texts(&startup()[0]));
    click(&startup()[1], "ON");
    wait_for("on", || on(1) == "ON" && texts(&startup()[1]).contains("Only to read: it was not shut down cleanly."));
    shot(app, "set-storage-3");
    click(&startup()[1], "OFF");
    wait_for("off", || on(1) == "OFF" && !texts(&startup()[1]).contains("Only to read"));
    // Refused: said, and the switch goes back.
    click(&startup()[2], "ON");
    wait_for("the complaint", || texts(&app.window).contains("couldn't be changed: no luck"));
    wait_for("back", || on(2) == "OFF");
    let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
    assert_eq!(asked, "set uuid-nvme0n1p1 rw\nset uuid-nvme0n1p1 off\nset uuid-sda3 rw\n");
    std::fs::remove_file(dir.join("asked")).unwrap();
    click(&row(app, "Trouble at startup"), "OFF");
    assert!(!file().storage.notify);
    settle();

    // Repair: a drive that was marked. First without the program for it.
    let report = |trouble: &str| {
        let s = format!(r#"{{"drives":[{{"uuid":"uuid-sda3","name":"Big2","result":"read-only","why":"Windows marked it for a check."{trouble}}}]}}"#);
        std::fs::write(dir.join("report"), s).unwrap();
    };
    report(r#","trouble":"marked""#);
    app.storage.refresh_for_test();
    wait_for("what's missing", || has_row(app, "Needs a repair") && texts(&row(app, "Needs a repair")).contains("sudo pacman -S ntfsprogs"));
    assert!(find::<gtk::Button>(&row(app, "Needs a repair"), |_| true).is_empty());
    std::fs::write(dir.join("ntfsfix"), "").unwrap();
    app.storage.refresh_for_test();
    wait_for("the button", || has_row(app, "Needs a repair") && !find::<gtk::Button>(&row(app, "Needs a repair"), |_| true).is_empty());
    click(&row(app, "Needs a repair"), "REPAIR");
    wait_for("the question", || has_row(app, "Repair Big2?"));
    assert!(texts(&row(app, "Repair Big2?")).contains("chkdsk"));
    shot(app, "set-storage-repair");
    click(&row(app, "Repair Big2?"), "CANCEL");
    wait_for("not asked", || has_row(app, "Needs a repair"));
    assert!(!dir.join("asked").exists(), "nothing is done without a yes");
    let script = |what: &str| {
        std::fs::write(&helper, format!("#!/bin/sh\necho \"$@\" >> {}/asked\nsleep 0.6\n{what}\n", dir.display())).unwrap();
    };
    script("echo 'papershell-drives: Its damage is beyond what Linux can repair. Start Windows …' >&2; exit 1");
    click(&row(app, "Needs a repair"), "REPAIR");
    wait_for("the question", || has_row(app, "Repair Big2?"));
    click(&row(app, "Repair Big2?"), "REPAIR");
    wait_for("at work", || has_row(app, "Repairing…"));
    wait_for("no", || has_row(app, "Not repaired"));
    assert!(texts(&row(app, "Not repaired")).contains("beyond"));
    click(&row(app, "Not repaired"), "OK");
    wait_for("again", || has_row(app, "Needs a repair"));
    script(&format!("printf '{{\"drives\":[]}}' > {}/report", dir.display()));
    click(&row(app, "Needs a repair"), "REPAIR");
    wait_for("the question", || has_row(app, "Repair Big2?"));
    click(&row(app, "Repair Big2?"), "REPAIR");
    wait_for("yes", || has_row(app, "Repaired"));
    click(&row(app, "Repaired"), "OK");
    wait_for("nothing more", || !has_row(app, "Repaired") && !has_row(app, "Needs a repair"));
    assert_eq!(std::fs::read_to_string(dir.join("asked")).unwrap(), "repair uuid-sda3\nrepair uuid-sda3\n");
    // Hibernated: no button at all.
    report(r#","trouble":"hibernated""#);
    app.storage.refresh_for_test();
    wait_for("the advice", || has_row(app, "Windows is hibernated"));
    assert!(find::<gtk::Button>(&row(app, "Windows is hibernated"), |_| true).is_empty());
    std::fs::remove_file(dir.join("report")).unwrap();
    app.storage.refresh_for_test();

    click(&row(app, "Games"), "UNMOUNT");
    wait_for("unmounted", || texts(&row(app, "Games")).contains("Not mounted"));
    // Pulled out: its section goes.
    fake.remove(&s.stick);
    fake.remove(&format!("{}/drives/stick", papershell_core::storage::model::ROOT));
    wait_for("gone", || !texts(&app.window).contains("SANDISK"));
}

fn file() -> Config {
    config::load().expect("config parses")
}

#[test]
#[ignore = "needs a display and XDG_CONFIG_HOME/XDG_STATE_HOME in a temp dir"]
fn every_control_writes_its_setting() {
    // SAFETY: before anything else runs.
    unsafe { std::env::set_var("PAPERSHELL_CONTROLLER", "fake") };
    for v in ["XDG_CONFIG_HOME", "XDG_STATE_HOME", "PAPERSHELL_SCREENS"] {
        assert!(std::env::var(v).is_ok_and(|d| d.starts_with("/tmp/")), "{v} must point into /tmp");
    }
    simulate_screens();
    // Never the real network: a bus of its own, with stand-ins on it.
    let bus = nm::Bus::start();
    // SAFETY: as above.
    unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &bus.address) };
    let fake_nm = nm::FakeNm::start(&bus.connect());
    let fake_bluez = bluez::FakeBluez::start(&bus.connect(), true);
    let disks = std::env::temp_dir().join(format!("papershell-settings-storage-{}", std::process::id()));
    let fake_udisks = udisks::FakeUdisks::start(&bus.connect(), &disks);
    // SAFETY: as above.
    unsafe {
        std::env::set_var("PAPERSHELL_MOUNTINFO", fake_udisks.mountinfo());
        std::env::set_var("PAPERSHELL_DRIVES", disks.join("papershell-drives"));
        std::env::set_var("PAPERSHELL_DRIVES_LIST", disks.join("list"));
        std::env::set_var("PAPERSHELL_DRIVES_REPORT", disks.join("report"));
        std::env::set_var("PAPERSHELL_TOOLS", &disks);
    }
    // The class, for a window rule while taking pictures.
    glib::set_prgname(Some("papershell-shot"));
    gtk::init().unwrap();
    let gapp = gtk::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE).build();
    gapp.register(gio::Cancellable::NONE).unwrap();
    let app = App::new(&gapp);
    assert_eq!(file(), Config { ..file() });

    // Grouped, About last; the digits go to the right pages.
    assert_eq!(Page::ALL.last(), Some(&Page::About));
    assert!(Page::ALL.is_sorted_by_key(|p| Page::ALL.iter().position(|q| q.group() == p.group())));
    let digits: Vec<u32> = Page::ALL.iter().filter_map(|p| p.digit()).collect();
    assert_eq!(digits, [1, 2, 3, 4, 5, 6, 7, 8, 9, 0]);
    for heading in ["DESKTOP", "SHELL", "CONNECTIONS", "INPUT", "SYSTEM"] {
        assert!(texts(&app.window).contains(heading));
    }

    // Every page builds.
    for p in Page::ALL {
        app.go(p);
        settle();
        assert!(texts(&app.window).contains(p.about()), "{p:?}");
    }

    displays(&app);
    network(&app, &fake_nm);
    bluetooth(&app, &fake_bluez);
    storage(&app, &fake_udisks);
    let _ = std::fs::remove_dir_all(&disks);

    // ── Audio ──
    app.go(Page::Audio);
    let before = file().audio.step;
    click(&row(&app, "Scroll step"), "+");
    assert_eq!(file().audio.step, before + 1);
    click(&row(&app, "Scroll step"), "−");
    click(&row(&app, "Highest volume"), "+");
    assert_eq!((file().audio.step, file().audio.max_volume), (before, 110));

    // ── Notifications ──
    app.go(Page::Notifications);
    click(&row(&app, "Screen"), "MAIN");
    let before = file().notifications.seconds;
    click(&row(&app, "Time on screen"), "+");
    click(&row(&app, "Over fullscreen apps"), "ON");
    let n = file().notifications;
    assert_eq!((n.monitor.as_str(), n.seconds, n.over_fullscreen), ("main", before + 1, true));

    // ── Controller ── (a made-up one; the real one is left alone)
    app.go(Page::Controller);
    click(&row(&app, "Light bar"), "COLOR");
    settle();
    let e = find::<gtk::Entry>(&row(&app, "Color"), |_| true)[0].clone();
    type_in(&e, "FF5A00");
    assert_eq!((file().controller.light.as_str(), file().controller.color.as_str()), ("color", "#ff5a00"));
    type_in(&e, "orange");
    assert!(e.has_css_class("bad"));
    click(&row(&app, "Brightness"), "−");
    click(&row(&app, "Lights under the touchpad"), "3");
    click(&row(&app, "Strength"), "−");
    click(&row(&app, "Right trigger"), "CLICK");
    settle();
    click(&row(&app, "Strength and start"), "+");
    click(&row(&app, "Hold on to these settings"), "ON");
    let c = file().controller;
    assert_eq!((c.brightness, c.player.as_str(), c.rumble, c.keep), (90, "3", 7, true));
    assert_eq!((c.right_trigger.effect.as_str(), c.right_trigger.strength, c.left_trigger.on()), ("click", 5, false));
    click(&row(&app, "Light bar"), "RAINBOW");
    settle();
    find::<gtk::Scale>(&row(&app, "Speed"), |_| true)[0].set_value(80.0);
    wait_for("the speed", || file().controller.rainbow_speed == 80);
    assert!(texts(&row(&app, "Speed")).contains("2.0 S"));
    click(&row(&app, "Light bar"), "SYSTEM");
    assert_eq!(file().controller.light, "system");

    // ── Power ──
    app.go(Page::Power);
    click(&row(&app, "Lock before suspending"), "OFF");
    assert!(!file().power.lock_on_suspend);
    click(&row(&app, "Lock screen"), "COMMAND");
    assert_eq!(file().power.lock, "i3lock");
    let e = find::<gtk::Entry>(&row(&app, "Lock command"), |_| true)[0].clone();
    type_in(&e, "my-lock --now");
    assert_eq!(file().power.lock, "my-lock --now");
    type_in(&e, "   ");
    assert!(e.has_css_class("bad"));
    assert_eq!(file().power.lock, "my-lock --now");
    click(&row(&app, "Lock screen"), "THEMED");
    assert_eq!(file().power.lock, "themed");
    let e = find::<gtk::Entry>(&row(&app, "Reboot"), |_| true)[0].clone();
    type_in(&e, "echo reboot");
    assert_eq!(file().power.reboot, "echo reboot");

    // ── Workspaces ──
    app.go(Page::Workspaces);
    let n = file().workspaces.per_monitor;
    click(&row(&app, "Workspaces per monitor"), "−");
    assert_eq!(file().workspaces.per_monitor, n - 1);
    click(&row(&app, "Workspaces per monitor"), "+");
    click(&row(&app, "Drag to rearrange"), "OFF");
    assert!(!file().windows.drag);
    click(&row(&app, "Drag to rearrange"), "ON");
    click(&row(&app, "Numbering"), "RESTART");
    assert!(file().workspaces.restart_per_monitor);
    click(&row(&app, "Numbering"), "CONTINUE");
    assert!(!file().workspaces.restart_per_monitor);
    let labels = file().workspaces.labels;
    let e = find::<gtk::Entry>(&row(&app, "Labels"), |_| true)[0].clone();
    type_in(&e, "web");
    assert_eq!(file().workspaces.labels[0], "web");
    assert_eq!(file().workspaces.labels[1..], labels[1..], "unused labels survive");
    let e = find::<gtk::Entry>(&row(&app, "Labels"), |_| true);
    type_in(&e[0], "a b");
    assert!(e[0].has_css_class("bad"));
    assert_eq!(file().workspaces.labels[0], "web");
    let mons = file().workspaces.monitors;
    if mons.len() > 1 {
        let down = find::<gtk::Button>(&app.window, |b| texts(b) == "\u{f063}" && b.is_sensitive());
        down[0].emit_clicked();
        settle();
        assert_eq!(file().workspaces.monitors, [mons[1].clone(), mons[0].clone()]);
    }

    // ── Launcher ──
    app.go(Page::Launcher);
    let web = file().launcher.web;
    let shortcuts = || row(&app, "Search the web from the launcher");
    click(&shortcuts(), "ADD SHORTCUT");
    assert_eq!(file().launcher.web, web, "an empty shortcut isn't saved");
    assert!(texts(&shortcuts()).contains("Not saved yet"));
    let e = find::<gtk::Entry>(&shortcuts(), |_| true);
    let last = e.len() - 3;
    e[last].set_text("dd");
    e[last + 1].set_text("DuckDuckGo");
    type_in(&e[last + 2], "https://duckduckgo.com/?q={}");
    assert_eq!(file().launcher.web.last().unwrap().name, "DuckDuckGo");
    let up = find::<gtk::Button>(&shortcuts(), |b| texts(b) == "\u{f062}");
    up.last().unwrap().emit_clicked();
    settle();
    let now = file().launcher.web;
    assert_eq!(now[now.len() - 2].key, "dd");
    let del = find::<gtk::Button>(&shortcuts(), |b| texts(b) == "\u{f00d}");
    del[now.len() - 2].emit_clicked();
    settle();
    assert_eq!(file().launcher.web, web);
    let e = find::<gtk::Entry>(&row(&app, "Folders to skip"), |_| true)[0].clone();
    let dirs = file().launcher.file_ignore;
    type_in(&e, "vendor");
    assert!(file().launcher.file_ignore.contains(&"vendor".to_string()));
    let x = find::<gtk::Button>(&row(&app, "Folders to skip"), |b| texts(b) == "\u{f00d}");
    x.last().unwrap().emit_clicked();
    settle();
    assert_eq!(file().launcher.file_ignore, dirs);

    // ── Appearance ──
    app.go(Page::Appearance);
    settle();
    click(&row(&app, "Picker position"), "BOTTOM");
    assert_eq!(file().wallpaper.position, "bottom");
    click(&row(&app, "Live preview"), "OFF");
    assert!(!file().wallpaper.live_preview);
    let e = find::<gtk::Entry>(&row(&app, "Wallpaper folder"), |_| true)[0].clone();
    type_in(&e, "/nope/nothing");
    assert!(e.has_css_class("bad"));
    type_in(&e, "/tmp");
    assert_eq!(file().wallpaper.dir, "/tmp");

    // Comments are still there.
    assert!(std::fs::read_to_string(config::path()).unwrap().contains("# Volume change per scroll tick"));

    // ── A broken file: explained, not overwritten, and it recovers ──
    let good = std::fs::read_to_string(config::path()).unwrap();
    std::fs::write(config::path(), "[audio\nstep = 5").unwrap();
    settle();
    settle();
    assert!(texts(&app.window).contains("has a mistake in it"));
    std::fs::write(config::path(), &good).unwrap();
    settle();
    settle();
    assert!(!texts(&app.window).contains("has a mistake in it"));
    // ── Edited by hand: the page follows ──
    app.go(Page::Audio);
    std::fs::write(config::path(), good.replace("step = ", "step = 1")).unwrap();
    settle();
    settle();
    assert!(texts(&row(&app, "Scroll step")).contains(&format!("{} %", file().audio.step)));
}
