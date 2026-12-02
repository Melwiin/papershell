//! The Bluetooth panel: the devices, and a search for new ones that runs only
//! while it's asked for.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::{pango, prelude::*};
use papershell_core::icon::Icon;
use papershell_core::bluetooth::{Bluetooth, Busy, Device, State};

use super::glyph;
use crate::display_cards::{mono, plain};
use crate::parts::{OnOff, button, footer, clear, hint, set_class};

const LIST_HEIGHT: i32 = 300;

pub struct BluetoothPanel {
    pub widget: gtk::Box,
    bt: Rc<Bluetooth>,
    switch: OnOff,
    hint: gtk::Label,
    start: gtk::Button,
    devices: List,
    add: gtk::Box,
    add_hint: gtk::Label,
    search: gtk::Button,
    found: List,
    searching: Cell<bool>,
    is_open: Cell<bool>,
    me: Weak<BluetoothPanel>,
}

struct List {
    scroller: gtk::ScrolledWindow,
    list: gtk::Box,
    rows: RefCell<Vec<Rc<Row>>>,
}

struct Row {
    path: String,
    widget: gtk::Box,
    button: gtk::Button,
    icon: Icon,
    name: gtk::Label,
    note: gtk::Label,
    detail: gtk::Box,
}

impl Row {
    fn new(path: &str) -> Rc<Row> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        widget.add_css_class("net-row");
        let button = gtk::Button::new();
        button.add_css_class("device-row");
        button.set_cursor_from_name(Some("pointer"));
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        let mark = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        mark.add_css_class("mark");
        mark.set_valign(gtk::Align::Center);
        let icon = Icon::new("", 20);
        icon.add_css_class("bt-icon");
        let name = plain("", "net-name");
        name.set_hexpand(true);
        name.set_wrap(false);
        name.set_ellipsize(pango::EllipsizeMode::End);
        let note = mono("", "net-note");
        for w in [mark.upcast_ref::<gtk::Widget>(), icon.upcast_ref(), name.upcast_ref(), note.upcast_ref()] {
            line.append(w);
        }
        button.set_child(Some(&line));
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 10);
        detail.add_css_class("net-detail");
        detail.set_visible(false);
        widget.append(&button);
        widget.append(&detail);
        Rc::new(Row { path: path.to_owned(), widget, button, icon, name, note, detail })
    }

    fn update(&self, d: &Device, failed: bool) {
        self.icon.set(glyph(d.kind));
        self.name.set_text(&d.name);
        let note = match (d.busy, d.connected, d.battery) {
            (Some(Busy::Pairing), ..) => "PAIRING".into(),
            (Some(Busy::Connecting), ..) => "CONNECTING".into(),
            (Some(Busy::Disconnecting), ..) => "DISCONNECTING".into(),
            _ if failed => "FAILED".into(),
            (None, true, Some(n)) => format!("{n} %"),
            (None, true, None) => "CONNECTED".into(),
            _ => String::new(),
        };
        self.note.set_text(&note);
        self.note.set_visible(!note.is_empty());
        set_class(&self.note, "warn", note == "FAILED" || d.connected && d.battery.is_some_and(|n| n < 20));
        set_class(&self.button, "selected", d.connected);
        set_class(&self.button, "busy", d.busy.is_some());
        let said = match (d.connected, d.battery) {
            (true, Some(n)) => format!("{}, connected, battery {n} percent", d.name),
            (true, None) => format!("{}, connected", d.name),
            _ if note.is_empty() => d.name.clone(),
            _ => format!("{}, {}", d.name, note.to_lowercase()),
        };
        self.button.update_property(&[gtk::accessible::Property::Label(&said)]);
    }

    fn unfolded(&self) -> bool {
        self.detail.get_visible()
    }

    fn fold(&self) {
        self.detail.set_visible(false);
        clear(&self.detail);
    }
}

impl List {
    fn new() -> Self {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("device-list");
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(LIST_HEIGHT)
            .child(&list)
            .build();
        List { scroller, list, rows: RefCell::default() }
    }

    /// Rows that are there keep their place.
    fn show(&self, devices: &[Device], failed: Option<&str>, clicked: impl Fn(&Rc<Row>) + Clone + 'static) {
        let mut rows = self.rows.take();
        rows.retain(|r| {
            let keep = devices.iter().any(|d| d.path == r.path);
            if !keep {
                self.list.remove(&r.widget);
            }
            keep
        });
        for d in devices {
            let row = match rows.iter().find(|r| r.path == d.path) {
                Some(r) => r.clone(),
                None => {
                    let r = Row::new(&d.path);
                    let (weak, f) = (Rc::downgrade(&r), clicked.clone());
                    r.button.connect_clicked(move |_| {
                        if let Some(r) = weak.upgrade() {
                            f(&r);
                        }
                    });
                    self.list.append(&r.widget);
                    rows.push(r.clone());
                    r
                }
            };
            row.update(d, failed == Some(d.path.as_str()));
        }
        self.scroller.set_visible(!rows.is_empty());
        *self.rows.borrow_mut() = rows;
    }

    fn reset(&self) {
        for r in self.rows.take() {
            self.list.remove(&r.widget);
        }
    }

    fn rows(&self) -> Vec<Rc<Row>> {
        self.rows.borrow().clone()
    }
}

fn head(title: &str, end: &impl IsA<gtk::Widget>) -> gtk::Box {
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let t = mono(title, "section-title");
    t.set_hexpand(true);
    t.set_valign(gtk::Align::Center);
    h.append(&t);
    h.append(end);
    h
}

impl BluetoothPanel {
    pub fn new(bt: &Rc<Bluetooth>, settings: impl Fn() + 'static) -> Rc<Self> {
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let main = gtk::Box::new(gtk::Orientation::Vertical, 14);
        main.add_css_class("section");
        let b = bt.clone();
        let switch = OnOff::new(move |on| if b.state().adapter.is_some() { b.set_on(on) } else if on { b.start_service() });
        main.append(&head("BLUETOOTH", &switch.widget));
        let first_hint = hint("");
        main.append(&first_hint);
        let b = bt.clone();
        let start = button("TURN ON", "btn-solid", move || b.start_service());
        start.set_halign(gtk::Align::Start);
        main.append(&start);
        let devices = List::new();
        main.append(&devices.scroller);
        widget.append(&main);

        let add = gtk::Box::new(gtk::Orientation::Vertical, 14);
        add.add_css_class("section");
        let p = Rc::new_cyclic(|me: &Weak<BluetoothPanel>| {
            let m = me.clone();
            let search = button("ADD DEVICE", "btn-outline", move || {
                if let Some(p) = m.upgrade() {
                    p.set_searching(!p.searching.get());
                }
            });
            add.append(&head("NEW DEVICES", &search));
            let add_hint = hint("");
            add.append(&add_hint);
            let found = List::new();
            add.append(&found.scroller);
            widget.append(&add);
            widget.append(&footer(settings));
            BluetoothPanel {
                widget,
                bt: bt.clone(),
                switch,
                hint: first_hint,
                start,
                devices,
                add,
                add_hint,
                search,
                found,
                searching: Cell::new(false),
                is_open: Cell::new(false),
                me: me.clone(),
            }
        });
        let weak = Rc::downgrade(&p);
        bt.connect(move |st| {
            if let Some(p) = weak.upgrade() {
                p.update(st);
            }
        });
        p
    }

    /// The panel is about to be shown.
    pub fn opened(&self) {
        if self.is_open.replace(true) {
            return;
        }
        self.devices.reset();
        self.found.reset();
        self.bt.update();
        self.update(&self.bt.state());
    }

    pub fn closed(&self) {
        self.is_open.set(false);
        self.set_searching(false);
        self.bt.clear_failure();
    }

    fn set_searching(&self, on: bool) {
        if self.searching.replace(on) == on {
            return;
        }
        self.bt.search(on);
        self.found.reset();
        self.update(&self.bt.state());
    }

    fn update(&self, st: &State) {
        if !self.is_open.get() {
            return;
        }
        if !st.on() {
            // A search doesn't survive that.
            self.searching.set(false);
        }
        self.switch.set(st.on());
        self.start.set_visible(st.adapter.is_none() && !st.running);
        self.start.set_sensitive(!st.starting);
        let text = match () {
            _ if st.problem.is_some() => st.problem.clone().unwrap_or_default(),
            _ if st.starting => "Starting…".into(),
            _ if !st.running => "Bluetooth isn't running. Turning it on starts it now and with the computer. You'll be asked for your password.".into(),
            _ if st.adapter.is_none() => "No Bluetooth adapter.".into(),
            _ if !st.on() => "Bluetooth is off.".into(),
            _ if st.devices.is_empty() => "No devices yet.".into(),
            _ => String::new(),
        };
        set_class(&self.hint, "warn", st.problem.is_some());
        self.hint.set_text(&text);
        self.hint.set_visible(!text.is_empty());

        let failed = st.failed.as_ref().map(|(p, _)| p.as_str());
        let click = {
            let me = self.me.clone();
            move |r: &Rc<Row>| {
                if let Some(p) = me.upgrade() {
                    p.clicked(r);
                }
            }
        };
        let on = st.on();
        self.devices.show(if on { &st.devices } else { &[] }, failed, click.clone());

        self.add.set_visible(on);
        let searching = self.searching.get();
        // What's being paired stays, even when it's out of sight for a moment.
        let found: Vec<Device> = st.found.iter().filter(|d| searching || d.busy.is_some()).cloned().collect();
        self.found.show(&found, failed, click);
        self.add_hint.set_visible(searching && found.is_empty());
        self.add_hint.set_text("Looking… Put the device into pairing mode.");
        if let Some(l) = self.search.child().and_downcast::<gtk::Label>() {
            l.set_text(if searching { "STOP" } else { "ADD DEVICE" });
        }

        if let Some((path, why)) = &st.failed {
            let rows = self.rows();
            if let Some(r) = rows.iter().find(|r| r.path == *path && !r.unfolded()) {
                self.explain(r, st, why);
            }
        }
    }

    fn rows(&self) -> Vec<Rc<Row>> {
        let mut v = self.devices.rows();
        v.extend(self.found.rows());
        v
    }

    fn clicked(&self, r: &Rc<Row>) {
        let unfolded = r.unfolded();
        for x in self.rows() {
            x.fold();
        }
        let failed = self.bt.state().failed.is_some_and(|(p, _)| p == r.path);
        self.bt.clear_failure();
        let st = self.bt.state();
        let Some(d) = st.device(&r.path) else { return };
        match d.busy {
            Some(_) if unfolded => {}
            Some(Busy::Disconnecting) => {}
            Some(_) => {
                let (bt, path) = (self.bt.clone(), r.path.clone());
                self.actions(r, vec![("CANCEL", "btn-solid", Box::new(move || bt.stop(&path)))]);
            }
            None if failed && unfolded => {}
            None if d.connected => {
                if !unfolded {
                    let (bt, path) = (self.bt.clone(), r.path.clone());
                    let off: Box<dyn Fn()> = Box::new(move || bt.disconnect_device(&path));
                    self.actions(r, vec![self.forget(r), ("DISCONNECT", "btn-solid", off)]);
                }
            }
            None if d.paired => self.bt.connect_device(&r.path),
            None => self.bt.pair(&r.path),
        }
    }

    fn forget(&self, r: &Row) -> (&'static str, &'static str, Box<dyn Fn()>) {
        let (bt, path) = (self.bt.clone(), r.path.clone());
        ("FORGET", "btn-outline", Box::new(move || bt.forget(&path)))
    }

    /// Why it didn't work, and what now.
    fn explain(&self, r: &Rc<Row>, st: &State, why: &str) {
        let paired = st.device(&r.path).is_some_and(|d| d.paired);
        let (bt, path) = (self.bt.clone(), r.path.clone());
        let again: Box<dyn Fn()> = Box::new(move || if paired { bt.connect_device(&path) } else { bt.pair(&path) });
        let mut list = vec![("TRY AGAIN", "btn-solid", again)];
        if paired {
            list.insert(0, self.forget(r));
        }
        self.actions(r, list);
        r.detail.prepend(&hint(why));
    }

    fn actions(&self, r: &Rc<Row>, list: Vec<(&'static str, &'static str, Box<dyn Fn()>)>) {
        clear(&r.detail);
        let h = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        h.set_halign(gtk::Align::End);
        for (label, class, f) in list {
            let row = Rc::downgrade(r);
            h.append(&button(label, class, move || {
                if let Some(r) = row.upgrade() {
                    r.fold();
                }
                f();
            }));
        }
        r.detail.append(&h);
        r.detail.set_visible(true);
    }
}
