//! Small pieces the panels are made of.

use gtk::prelude::*;

use crate::display_cards::{mono, plain};

pub fn set_class(w: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on { w.add_css_class(class) } else { w.remove_css_class(class) }
}

pub fn button(label: &str, class: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class(class);
    b.set_cursor_from_name(Some("pointer"));
    b.set_child(Some(&mono(label, "btn-label")));
    b.connect_clicked(move |_| f());
    b
}

pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

pub fn hint(text: &str) -> gtk::Label {
    let l = plain(text, "hint");
    l.set_xalign(0.0);
    l.set_wrap(true);
    l
}

/// A section's title, with something at the end of the line.
pub fn head(title: &str, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let t = mono(title, "section-title");
    t.set_hexpand(true);
    t.set_valign(gtk::Align::Center);
    h.append(&t);
    h.append(end);
    h
}

/// The way to the settings, at the bottom of a panel.
pub fn footer(f: impl Fn() + 'static) -> gtk::Button {
    let b = button("SETTINGS", "panel-foot", f);
    if let Some(l) = b.child() {
        l.set_halign(gtk::Align::Center);
    }
    b
}

/// [ ON | OFF ]
pub struct OnOff {
    pub widget: gtk::Box,
    on: gtk::Button,
    off: gtk::Button,
}

impl OnOff {
    pub fn new(f: impl Fn(bool) + 'static) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        widget.add_css_class("segmented");
        let f = std::rc::Rc::new(f);
        let segment = |label: &str, v: bool| {
            let f = f.clone();
            let b = button(label, "seg", move || f(v));
            widget.append(&b);
            b
        };
        let (on, off) = (segment("ON", true), segment("OFF", false));
        OnOff { widget, on, off }
    }

    pub fn set(&self, on: bool) {
        set_class(&self.on, "selected", on);
        set_class(&self.off, "selected", !on);
    }
}
