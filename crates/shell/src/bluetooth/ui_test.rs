//! Clicks through the Bluetooth panel against a stand-in BlueZ:
//!
//!   cargo test -p papershell bluetooth_panel -- --ignored
//!
//! Shows the panel for a few seconds, without taking the keyboard. With
//! PAPERSHELL_SHOTS=DIR it leaves pictures there.

#[path = "../../../core/fake/bluez.rs"]
#[allow(dead_code)]
mod bluez;

use std::rc::Rc;

use bluez::{Bus, FakeBluez, Manner, until};
use gtk::prelude::*;
use papershell_core::bluetooth::agent;
use papershell_core::bluetooth::{Bluetooth, Busy};
use papershell_core::theme::Theme;

use super::{BluetoothPanel, Pairing};
use crate::panel::Panel;
use crate::test_ui::{Look, find, settle, texts};
use crate::x11::Rect;

fn rows(root: &impl IsA<gtk::Widget>) -> Vec<gtk::Box> {
    find::<gtk::Box>(root, &|b| b.has_css_class("net-row"))
}

/// What a row says, without its icon.
fn says(r: &gtk::Box) -> String {
    texts(r).split('|').skip(1).collect::<Vec<_>>().join("|")
}

fn row(root: &impl IsA<gtk::Widget>, name: &str) -> gtk::Box {
    let all = rows(root);
    all.iter().find(|r| says(r).split('|').next() == Some(name)).unwrap_or_else(|| panic!("{name} in {}", texts(root))).clone()
}

fn click_row(root: &impl IsA<gtk::Widget>, name: &str) {
    find::<gtk::Button>(&row(root, name), &|_| true)[0].emit_clicked();
    settle(60);
}

fn click(root: &impl IsA<gtk::Widget>, label: &str) {
    let b = find::<gtk::Button>(root, &|b| texts(b) == label);
    assert_eq!(b.len(), 1, "{label} in {}", texts(root));
    b[0].emit_clicked();
    settle(60);
}

#[test]
#[ignore = "opens a window"]
fn bluetooth_panel() {
    let bus = Bus::start();
    let bt = Bluetooth::start_with(&bus.connect(), || true, &["true"]);
    gtk::init().expect("display");
    let app = gtk::Application::new(Some("dev.papershell.BluetoothTest"), gtk::gio::ApplicationFlags::NON_UNIQUE);
    app.register(gtk::gio::Cancellable::NONE).expect("app");
    let look = Look::new();
    let panel = BluetoothPanel::new(&bt);
    let ui = panel.widget.clone();
    let frame = Panel::new(&app, "bluetooth-test", 400, &ui);
    look.theme(Theme::Paper);

    // Not running yet.
    panel.opened();
    frame.show_at(520);
    settle(300);
    assert!(texts(&ui).contains("Bluetooth isn't running"));
    look.shot(&ui, "bt-1-start");

    // The cell.
    let cell = super::cell(&bt, |_| {});
    assert!(gtk::prelude::WidgetExt::get_visible(&cell) && !cell.has_css_class("on"));

    let pairing = Pairing::new(&app, &bt, || Some(Rect { x: 0, y: 0, w: 1200, h: 900 }));
    pairing.may_focus.set(false);
    let (p1, p2) = (Rc::downgrade(&pairing), Rc::downgrade(&pairing));
    let _agent =
        agent::start(&bt, move |q| p1.upgrade().unwrap().ask(q), move || p2.upgrade().unwrap().over()).expect("agent");
    click(&ui, "TURN ON");
    let fake = FakeBluez::start(&bus.connect(), false);
    until("no devices", || texts(&ui).contains("No devices yet."));
    until("the agent", || fake.agent.borrow().is_some());
    assert!(cell.has_css_class("on"));

    let phones = fake.device(1, "Northwind Headphones", "audio-headset", true, None, Manner::Easy);
    let pad = fake.device(2, "DualSense Wireless Controller", "input-gaming", true, None, Manner::Away);
    fake.device(10, "Trackball with a very long product name indeed", "input-mouse", true, None, Manner::Easy);
    until("devices", || rows(&ui).len() == 3);
    click_row(&ui, "Northwind Headphones");
    until("connected", || says(&row(&ui, "Northwind Headphones")).contains("CONNECTED"));
    assert_eq!(texts(&cell).split('|').next_back(), Some("1"));
    fake.battery(&phones, 80);
    until("battery", || says(&row(&ui, "Northwind Headphones")).contains("80 %"));
    click_row(&ui, "Northwind Headphones");
    look.shot(&ui, "bt-2-devices");
    click(&ui, "DISCONNECT");
    until("disconnected", || !says(&row(&ui, "Northwind Headphones")).contains("80 %"));

    // Out of reach: says so, and can be tried again.
    click_row(&ui, "DualSense Wireless Controller");
    until("failed", || says(&row(&ui, "DualSense Wireless Controller")).contains("Out of reach"));
    look.shot(&ui, "bt-3-failed");
    fake.manner(&pad, Manner::Easy);
    click(&ui, "TRY AGAIN");
    until("there", || bt.state().device(&pad).unwrap().connected);

    // New ones.
    assert_eq!(rows(&ui).len(), 3);
    click(&ui, "ADD DEVICE");
    until("looking", || bt.state().adapter.unwrap().searching);
    assert!(texts(&ui).contains("pairing mode"));
    let phone = fake.device(3, "Blue Phone", "phone", false, Some(-40), Manner::Compare);
    let old = fake.device(4, "Car radio", "audio-card", false, Some(-50), Manner::Code("0000"));
    let keys = fake.device(5, "Paper Keyboard", "input-keyboard", false, Some(-60), Manner::Keyboard);
    fake.device(6, "", "", false, Some(-30), Manner::Easy);
    until("found", || rows(&ui).len() == 6);
    look.theme(Theme::Ink);
    look.shot(&ui, "bt-4-found");

    // Compare.
    let card = pairing.window.child().expect("card");
    let shown = || pairing.window.is_visible();
    click_row(&ui, "Blue Phone");
    until("the question", shown);
    settle(250);
    assert!(texts(&card).contains("Pair with Blue Phone?") && texts(&card).contains("123 456"));
    look.shot(&card, "bt-5-compare");
    click(&card, "CANCEL");
    until("refused", || bt.state().device(&phone).unwrap().busy.is_none());
    assert!(!shown() && bt.state().failed.is_none());
    click_row(&ui, "Blue Phone");
    until("the question", shown);
    click(&card, "PAIR");
    until("the phone", || bt.state().device(&phone).unwrap().connected);
    assert!(!shown());

    // Type here: nothing isn't a code.
    look.theme(Theme::Paper);
    click_row(&ui, "Car radio");
    until("the question", shown);
    click(&card, "PAIR");
    assert!(shown() && texts(&card).contains("1 to 16 characters"));
    look.shot(&card, "bt-6-code");
    let e = find::<gtk::Entry>(&card, &|_| true).pop().expect("entry");
    e.set_text("0000");
    e.emit_activate();
    until("the radio", || bt.state().device(&old).unwrap().paired);

    // Type there.
    click_row(&ui, "Paper Keyboard");
    until("the code", shown);
    assert!(texts(&card).contains("Type this on Paper Keyboard") && texts(&card).contains("004 242"));
    until("half of it", || find::<gtk::Box>(&card, &|b| b.has_css_class("meter-cell") && b.has_css_class("on")).len() == 3);
    look.shot(&card, "bt-7-type");
    until("done", || !shown());
    until("the keyboard", || bt.state().device(&keys).unwrap().paired);

    // Out of the blue: a question nobody here started.
    let stranger = fake.device(7, "Stranger", "computer", false, Some(-70), Manner::Easy);
    until("the stranger", || bt.state().device(&stranger).is_some());
    let f = fake.clone();
    let ask = papershell_core::bus::path(&stranger);
    gtk::glib::spawn_future_local(async move {
        let _ = f.ask("RequestAuthorization", (ask,).to_variant()).await;
    });
    until("the question", shown);
    assert!(texts(&card).contains("It wants to pair with this computer."));
    click(&card, "CANCEL");
    assert!(!shown());

    // Pairing can be stopped.
    fake.device(8, "Slow thing", "", false, Some(-70), Manner::Endless);
    until("slow", || rows(&ui).iter().any(|r| says(r).starts_with("Slow thing")));
    click_row(&ui, "Slow thing");
    assert!(says(&row(&ui, "Slow thing")).contains("PAIRING"));
    click_row(&ui, "Slow thing");
    click(&ui, "CANCEL");
    until("stopped", || !bt.state().found.iter().any(|d| d.busy == Some(Busy::Pairing)));
    assert!(bt.state().failed.is_none());

    // Forget.
    until("idle", || bt.state().device(&old).unwrap().connected);
    click_row(&ui, "Car radio");
    click(&ui, "FORGET");
    until("forgotten", || bt.state().device(&old).is_none());

    // Closing stops looking.
    frame.hide();
    panel.closed();
    until("not looking", || !bt.state().adapter.unwrap().searching);
    panel.opened();
    frame.show_at(520);
    click(&ui, "OFF");
    until("off", || texts(&ui).contains("Bluetooth is off."));
    assert!(rows(&ui).is_empty() && !cell.has_css_class("on"));
    look.shot(&ui, "bt-8-off");
    frame.hide();
}
