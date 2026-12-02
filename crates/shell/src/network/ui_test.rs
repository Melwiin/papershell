//! Clicks through the network panel against a stand-in NetworkManager:
//!
//!   cargo test -p papershell network_panel -- --ignored
//!
//! Shows the panel for a few seconds, without taking the keyboard. With
//! PAPERSHELL_SHOTS=DIR it leaves pictures there.

#[path = "../../../core/fake/nm.rs"]
#[allow(dead_code)]
mod nm;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use nm::{Bus, FakeNm, until};
use papershell_core::network::{Link, Network, agent};
use papershell_core::theme::Theme;

use super::panel::{Callbacks, NetworkPanel};
use crate::panel::Panel;
use crate::test_ui::{Look, find, settle, texts};

struct Ui {
    root: gtk::Box,
    look: Look,
}

impl Ui {
    fn row(&self, name: &str) -> gtk::Box {
        let rows = find::<gtk::Box>(&self.root, &|b| b.has_css_class("net-row") && texts(b).split('|').next() == Some(name));
        assert_eq!(rows.len(), 1, "row {name} in {}", texts(&self.root));
        rows[0].clone()
    }
    fn click_row(&self, name: &str) {
        find::<gtk::Button>(&self.row(name), &|_| true)[0].emit_clicked();
        settle(120);
    }
    fn click(&self, name: &str, label: &str) {
        let b = find::<gtk::Button>(&self.row(name), &|b| texts(b) == label);
        assert_eq!(b.len(), 1, "{label} in {}", texts(&self.row(name)));
        b[0].emit_clicked();
        settle(120);
    }
    fn entry(&self, name: &str) -> Option<gtk::Entry> {
        find::<gtk::Entry>(&self.row(name), &|_| true).pop()
    }
}

#[test]
#[ignore = "opens a window"]
fn network_panel() {
    let bus = Bus::start();
    let fake = FakeNm::start(&bus.connect());
    fake.access_point(1, "Northwind", 92, 5180, 0x588);
    fake.access_point(2, "Northwind Guest", 88, 2437, 0);
    fake.access_point(3, "Blue Door", 64, 5200, 0x488);
    fake.access_point(4, "eduroam", 58, 5220, 0x288);
    fake.access_point(5, "printer-4F2A", 33, 2412, 0x188);
    fake.access_point(6, "A network with a name that is far too long", 12, 2412, 0x188);
    fake.remember("Northwind", Some("paper and ink"));
    fake.password("Northwind", "paper and ink");
    fake.password("Blue Door", "open sesame");
    let net = Network::start(&bus.connect());
    until("networks", || net.state().networks.len() == 6 && net.state().networks[0].saved.is_some());

    gtk::init().expect("display");
    let app = gtk::Application::new(Some("dev.papershell.NetworkTest"), gtk::gio::ApplicationFlags::NON_UNIQUE);
    app.register(gtk::gio::Cancellable::NONE).expect("app");
    let (typing, shown, pages) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)), Rc::new(RefCell::new(Vec::new())));
    let (t, s, b) = (typing.clone(), shown.clone(), pages.clone());
    let panel = NetworkPanel::new(
        &net,
        Callbacks {
            typing: Box::new(move |on| t.set(on)),
            show: Box::new(move || s.set(s.get() + 1)),
            settings: Box::new(|| {}),
            browse: Box::new(move |u| b.borrow_mut().push(u.to_owned())),
        },
    );
    let frame = Panel::new(&app, "network-test", 400, &panel.widget);
    let ui = Ui { root: panel.widget.clone(), look: Look::new() };
    ui.look.theme(Theme::Paper);
    panel.opened();
    frame.show_at(520);
    settle(300);
    let (p1, p2) = (Rc::downgrade(&panel), Rc::downgrade(&panel));
    let _agent = agent::start(&net, move |r| p1.upgrade().unwrap().ask(r), move |c| p2.upgrade().unwrap().ask_no_more(c));
    until("a scan", || *fake.scans.borrow() > 0);
    ui.look.shot(&ui.root, "1-list");
    assert!(texts(&ui.root).contains("1 GBIT/S · 192.168.1.20"));
    assert!(texts(&ui.row("Northwind")).contains("SAVED"));

    // A known network connects at once, and can be left again.
    ui.click_row("Northwind");
    assert!(texts(&ui.row("Northwind")).contains("CONNECTING"));
    until("Northwind", || texts(&ui.row("Northwind")).contains("CONNECTED"));
    until("an address", || texts(&ui.root).contains("5 GHZ · 866 MBIT/S · 192.168.1.77"));
    ui.click_row("Northwind");
    ui.look.shot(&ui.root, "2-connected");
    ui.click("Northwind", "DISCONNECT");
    until("left", || texts(&ui.row("Northwind")).contains("SAVED"));
    assert!(!texts(&ui.row("Northwind")).contains("DISCONNECT"));

    // A new one wants a password; a wrong one is asked again.
    ui.click_row("Blue Door");
    assert!(typing.get());
    let e = ui.entry("Blue Door").expect("password field");
    e.emit_activate();
    assert!(texts(&ui.row("Blue Door")).contains("Enter the password."));
    e.set_text("hunter22");
    // New strengths don't disturb what's being typed.
    fake.set("/org/freedesktop/NetworkManager/AccessPoint/3", "org.freedesktop.NetworkManager.AccessPoint", vec![("Strength", 90u8.to_variant())]);
    settle(200);
    assert_eq!(ui.entry("Blue Door").unwrap().text(), "hunter22");
    ui.click("Blue Door", "SHOW");
    assert!(gtk::prelude::EntryExt::is_visible(&e));
    ui.click("Blue Door", "HIDE");
    ui.look.shot(&ui.root, "3-password");
    ui.click("Blue Door", "CONNECT");
    assert!(!typing.get() && ui.entry("Blue Door").is_none());
    until("asked again", || ui.entry("Blue Door").is_some());
    assert!(texts(&ui.row("Blue Door")).contains("doesn't work") && typing.get());
    assert_eq!(ui.entry("Blue Door").unwrap().text(), "");
    ui.look.theme(Theme::Ink);
    ui.look.shot(&ui.root, "4-wrong");
    let e = ui.entry("Blue Door").unwrap();
    e.set_text("open sesame");
    e.emit_activate();
    until("Blue Door", || net.state().network(b"Blue Door").unwrap().link == Link::Connected);
    assert!(!typing.get());

    // Giving up is no failure, and forgets the attempt.
    ui.click_row("printer-4F2A");
    ui.click("printer-4F2A", "CANCEL");
    assert!(!typing.get() && net.state().failed.is_none());
    fake.password("printer-4F2A", "something");
    ui.click_row("printer-4F2A");
    ui.entry("printer-4F2A").unwrap().set_text("otherwise");
    ui.click("printer-4F2A", "CONNECT");
    until("asked", || ui.entry("printer-4F2A").is_some());
    ui.click("printer-4F2A", "CANCEL");
    until("no profile", || net.state().network(b"printer-4F2A").unwrap().saved.is_none());
    until("idle", || net.state().wifi.unwrap().link == Link::Disconnected);
    assert_eq!(net.state().failed, None);

    // One that doesn't answer says so on its row.
    fake.silent("printer-4F2A");
    ui.click_row("printer-4F2A");
    ui.entry("printer-4F2A").unwrap().set_text("something");
    ui.click("printer-4F2A", "CONNECT");
    until("failed", || net.state().failed.is_some());
    settle(150);
    ui.look.shot(&ui.root, "5-failed");
    assert!(texts(&ui.row("printer-4F2A")).contains("FAILED"));
    assert!(texts(&ui.row("printer-4F2A")).contains("didn't answer in time"));
    until("no profile", || net.state().network(b"printer-4F2A").unwrap().saved.is_none());
    // Trying again offers the field.
    ui.click_row("printer-4F2A");
    assert!(ui.entry("printer-4F2A").is_some());

    // Closing forgets the half-typed password.
    frame.hide();
    panel.closed();
    assert!(!typing.get() && net.state().failed.is_none());
    panel.opened();
    frame.show_at(520);
    settle(200);
    assert!(ui.entry("printer-4F2A").is_none());

    ui.click_row("eduroam");
    assert!(texts(&ui.row("eduroam")).contains("isn't supported yet"));

    // A network that wants a sign-in.
    fake.set("/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager", vec![("Connectivity", 2u32.to_variant())]);
    until("sign in", || texts(&ui.root).contains("SIGN IN"));
    ui.look.shot(&ui.root, "6-portal");
    find::<gtk::Button>(&ui.root, &|b| texts(b) == "SIGN IN")[0].emit_clicked();
    assert_eq!(*pages.borrow(), ["http://example.org"]);

    // Sharing: a code for the network in use.
    fake.set("/org/freedesktop/NetworkManager", "org.freedesktop.NetworkManager", vec![("Connectivity", 4u32.to_variant())]);
    let codes = || find::<gtk::Widget>(&ui.root, &|w| w.is::<papershell_core::qr::Code>()).len();
    ui.click_row("Northwind");
    until("Northwind", || texts(&ui.row("Northwind")).contains("CONNECTED"));
    ui.click_row("Northwind");
    ui.click("Northwind", "QR CODE");
    until("the code", || codes() == 1);
    ui.look.shot(&ui.root, "8-share");
    ui.click_row("Northwind");
    assert_eq!(codes(), 0);

    // The hotspot takes Wi-Fi over.
    let on_off = |section: &str, label: &str| {
        let s = find::<gtk::Box>(&ui.root, &|b| b.has_css_class("section") && texts(b).starts_with(section)).pop().expect("section");
        find::<gtk::Button>(&s, &|b| texts(b) == label)[0].emit_clicked();
        settle(100);
    };
    on_off("HOTSPOT", "ON");
    until("the hotspot", || texts(&ui.root).contains("is open."));
    assert!(!texts(&ui.row("Northwind")).contains("CONNECTED"));
    on_off("HOTSPOT", "QR CODE");
    until("its code", || codes() == 1);
    // The panel made room for it.
    let w = ui.root.root().and_downcast::<gtk::Window>().unwrap();
    until("room", || w.height() >= w.child().unwrap().measure(gtk::Orientation::Vertical, 400).1);
    ui.look.shot(&ui.root, "9-hotspot");
    on_off("HOTSPOT", "OFF");
    until("closed", || texts(&ui.root).contains("Shares your connection"));
    assert_eq!(codes(), 0);

    // VPNs: only there when there are any.
    assert!(!texts(&ui.root).contains("VPN"));
    fake.vpn("Office", false);
    fake.vpn("Club", true);
    until("the VPNs", || net.state().vpns.len() == 2);
    settle(150);
    let vpn = |name: &str, label: &str| {
        let l = find::<gtk::Box>(&ui.root, &|b| b.has_css_class("net-vpn") && texts(b).starts_with(name)).pop().expect("vpn");
        find::<gtk::Button>(&l, &|b| texts(b) == label)[0].emit_clicked();
    };
    vpn("Office", "ON");
    until("connected", || net.state().vpns.iter().any(|v| v.link == Link::Connected));
    vpn("Club", "ON");
    until("failure", || texts(&ui.root).contains("isn't stored"));
    ui.look.shot(&ui.root, "10-vpn");

    // Off.
    find::<gtk::Button>(&ui.root, &|b| texts(b) == "OFF")[0].emit_clicked();
    until("off", || texts(&ui.root).contains("Wi-Fi is off."));
    ui.look.shot(&ui.root, "7-off");
    find::<gtk::Button>(&ui.root, &|b| texts(b) == "ON")[0].emit_clicked();
    until("back", || !find::<gtk::Box>(&ui.root, &|b| b.has_css_class("net-row")).is_empty());
    assert!(shown.get() >= 2);
    frame.hide();
}
