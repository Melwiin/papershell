//! Bluetooth in the bar: a cell, a panel with the devices, and the questions
//! that come up while pairing.

mod pairing;
mod panel;
#[cfg(test)]
mod ui_test;

use std::rc::Rc;

use gtk::{gdk, prelude::*};
use papershell_core::bluetooth::{Bluetooth, Kind, State};

use crate::parts::set_class;
pub use pairing::Pairing;
pub use panel::BluetoothPanel;

const ON: &str = "\u{f00af}";
const OFF: &str = "\u{f00b2}";

fn glyph(kind: Kind) -> &'static str {
    match kind {
        Kind::Headphones => "\u{f025}",
        Kind::Speaker => "\u{f04c3}",
        Kind::Microphone => "\u{f130}",
        Kind::Gamepad => "\u{f11b}",
        Kind::Keyboard => "\u{f11c}",
        Kind::Mouse => "\u{f037d}",
        Kind::Tablet => "\u{f10a}",
        Kind::Phone => "\u{f10b}",
        Kind::Computer => "\u{f109}",
        Kind::Camera => "\u{f030}",
        Kind::Printer => "\u{f02f}",
        Kind::Watch => "\u{f0589}",
        Kind::Other => ON,
    }
}

fn label(st: &State) -> String {
    match st.connected() {
        _ if !st.on() => "Bluetooth: off".into(),
        0 => "Bluetooth: on".into(),
        1 => "Bluetooth: 1 device connected".into(),
        n => format!("Bluetooth: {n} devices connected"),
    }
}

/// The bar cell. Click: panel, right click: on and off.
pub fn cell(bt: &Rc<Bluetooth>, on_click: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cell");
    b.add_css_class("status");
    b.set_cursor_from_name(Some("pointer"));
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = gtk::Label::new(None);
    icon.add_css_class("icon");
    let count = gtk::Label::new(None);
    count.add_css_class("label-mono");
    count.add_css_class("bell-count");
    count.set_valign(gtk::Align::Center);
    h.append(&icon);
    h.append(&count);
    b.set_child(Some(&h));

    let right = gtk::GestureClick::new();
    right.set_button(gdk::BUTTON_SECONDARY);
    let (weak, b2) = (Rc::downgrade(bt), b.downgrade());
    right.connect_released(move |_, _, _, _| {
        let (Some(bt), Some(b)) = (weak.upgrade(), b2.upgrade()) else { return };
        let st = bt.state();
        if st.adapter.is_some() {
            bt.set_on(!st.on());
        } else {
            // It has to be started first; the panel says how.
            b.emit_clicked();
        }
    });
    b.add_controller(right);
    b.connect_clicked(on_click);

    let (b2, icon, count) = (b.downgrade(), icon.downgrade(), count.downgrade());
    bt.connect(move |st| {
        let (Some(b), Some(icon), Some(count)) = (b2.upgrade(), icon.upgrade(), count.upgrade()) else { return };
        icon.set_text(if st.on() { ON } else { OFF });
        let n = st.connected();
        count.set_text(&n.to_string());
        count.set_visible(st.on() && n > 0);
        set_class(&b, "on", st.on());
        b.set_visible(st.hardware);
        b.update_property(&[gtk::accessible::Property::Label(&label(st))]);
    });
    b
}
