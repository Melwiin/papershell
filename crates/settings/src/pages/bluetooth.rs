//! Bluetooth: the adapter, the devices and pairing.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use papershell_core::bluetooth::{Bluetooth, Busy, Device, Kind, State};
use papershell_core::config::Change;

use super::sound;
use crate::app::App;
use crate::live::Live;
use crate::widgets::{button, choices, field, row, section, segmented, stepper, text, toggle};

#[derive(Default)]
pub struct Model {
    bt: OnceCell<Option<Rc<Bluetooth>>>,
    live: Rc<Live>,
    searching: Cell<bool>,
    /// The device whose details are open, and how its sound can be.
    open: RefCell<Option<String>>,
    sound: RefCell<Option<sound::Sound>>,
}

impl Model {
    fn state(&self) -> State {
        self.bt.get().and_then(|b| b.as_ref()).map(|b| b.state()).unwrap_or_default()
    }

    fn bt(&self, app: &Rc<App>) -> Option<Rc<Bluetooth>> {
        self.bt
            .get_or_init(|| {
                let conn = papershell_core::bus::system().inspect_err(|e| app.complain(&e.to_string())).ok()?;
                let b = Bluetooth::start(&conn);
                let weak = Rc::downgrade(app);
                b.connect(move |_| {
                    if let Some(a) = weak.upgrade() {
                        a.bluetooth.live.refresh();
                    }
                });
                Some(b)
            })
            .clone()
    }

    /// Another page is shown: stop looking.
    pub fn left(&self) {
        if self.searching.replace(false) {
            if let Some(Some(b)) = self.bt.get() {
                b.search(false);
            }
        }
    }
}

fn act(app: &Rc<App>, f: impl Fn(&Rc<App>, &Rc<Bluetooth>) + 'static) -> impl Fn() + 'static {
    let weak = Rc::downgrade(app);
    move || {
        let Some(a) = weak.upgrade() else { return };
        if let Some(b) = a.bluetooth.bt(&a) {
            f(&a, &b);
        }
        a.bluetooth.live.refresh();
    }
}

fn switch(app: &Rc<App>, on: bool, f: impl Fn(&Rc<Bluetooth>, bool) + 'static) -> gtk::Box {
    let weak = Rc::downgrade(app);
    toggle(on, move |v| {
        if let Some(b) = weak.upgrade().and_then(|a| a.bluetooth.bt(&a)) {
            f(&b, v);
        }
    })
}

fn name_field(app: &Rc<App>, now: &str, f: impl Fn(&Rc<Bluetooth>, &str) + 'static) -> gtk::Box {
    let weak = Rc::downgrade(app);
    let e = field(now, "", move |v| {
        if let Some(b) = weak.upgrade().and_then(|a| a.bluetooth.bt(&a)) {
            f(&b, v);
        }
        Ok(())
    });
    e.set_width_request(280);
    e
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    if app.bluetooth.bt(app).is_none() {
        return vec![section("BLUETOOTH", &[row("No system bus", "Bluetooth can't be reached.", &text("", "set-desc"))])];
    }
    let m = &app.bluetooth;
    let weak = Rc::downgrade(app);
    let slot = |key: fn(&Model, &State) -> String, fill: fn(&Rc<App>, &State, &gtk::Box)| {
        let (w1, w2): (Weak<App>, Weak<App>) = (weak.clone(), weak.clone());
        m.live.slot(
            move || w1.upgrade().map(|a| key(&a.bluetooth, &a.bluetooth.state())).unwrap_or_default(),
            move |b| {
                if let Some(a) = w2.upgrade() {
                    fill(&a, &a.bluetooth.state(), b);
                }
            },
        )
    };
    let cfg = app.store.get().bluetooth;
    let saved = |key: &'static str| {
        let a = weak.clone();
        move |v: bool| {
            if let Some(a) = a.upgrade() {
                a.save(&[Change::bool("bluetooth", key, v)]);
            }
        }
    };
    let a = weak.clone();
    let start = segmented(&choices(&[("on", "ON"), ("off", "OFF"), ("last", "AS IT WAS")]), &cfg.start, move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::text("bluetooth", "start", v)]);
        }
    });
    let a = weak.clone();
    let low = stepper(cfg.low_battery as i64, (5, 50, 5), " %", move |v| {
        if let Some(a) = a.upgrade() {
            a.save(&[Change::int("bluetooth", "low_battery", v)]);
        }
    });
    vec![
        section(
            "BLUETOOTH",
            &[
                slot(
                    |_, s| {
                        let a = s.adapter.as_ref().map(|a| (a.on, a.visible, &a.name));
                        format!("{a:?} {} {} {} {:?}", s.hardware, s.running, s.starting, s.problem)
                    },
                    adapter,
                ),
                row("When the computer starts", "", &start),
            ],
        ),
        section(
            "DEVICES",
            &[slot(
                |m, s| {
                    format!(
                        "{} {:?} {:?} {:?} {:?}",
                        s.on(),
                        s.devices,
                        s.failed,
                        m.open.borrow(),
                        m.sound.borrow()
                    )
                },
                devices,
            )],
        ),
        section(
            "NEW DEVICES",
            &[slot(
                |m, s| {
                    let found: Vec<_> = s.found.iter().map(|d| (&d.path, &d.name, d.busy)).collect();
                    format!("{} {} {found:?} {:?}", s.on(), m.searching.get(), s.failed)
                },
                new_devices,
            )],
        ),
        section(
            "NOTIFICATIONS",
            &[
                row("Low battery", "Once when it's low, and once at half of that.", &toggle(cfg.notify_battery, saved("notify_battery"))),
                row("Low means", "", &low),
                row("Connecting didn't work", "Or pairing, when the Bluetooth panel is closed.", &toggle(cfg.notify_failed, saved("notify_failed"))),
            ],
        ),
        section(
            "IN THE BAR",
            &[
                row("Show Bluetooth", "", &toggle(cfg.show_in_bar, saved("show_in_bar"))),
                row("Show how many devices are connected", "", &toggle(cfg.show_count, saved("show_count"))),
            ],
        ),
    ]
}

fn adapter(app: &Rc<App>, st: &State, b: &gtk::Box) {
    let Some(a) = &st.adapter else {
        let (title, about) = match () {
            _ if !st.hardware => ("No Bluetooth adapter", "This computer has none, or it's switched off in the BIOS."),
            _ if st.starting => ("Starting…", ""),
            _ => ("Bluetooth isn't running", "Turning it on starts it now and with the computer. You'll be asked for your password."),
        };
        let on = button("TURN ON", "btn-solid", act(app, |_, b| b.start_service()));
        on.set_visible(st.hardware && !st.running);
        on.set_sensitive(!st.starting);
        let problem = st.problem.clone().unwrap_or_else(|| about.to_owned());
        b.append(&row(title, &problem, &on));
        return;
    };
    let about = st.problem.clone().unwrap_or_default();
    b.append(&row("Bluetooth", &about, &switch(app, a.on, |b, v| b.set_on(v))));
    if a.on {
        b.append(&row(
            "Name",
            "How other devices see this computer. Empty for its usual name.",
            &name_field(app, &a.name, |b, v| b.rename(v)),
        ));
        b.append(&row("Visible to others", "So they can pair with it. Ends by itself after three minutes.", &switch(app, a.visible, |b, v| b.set_visible(v))));
    }
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Headphones => "Headphones",
        Kind::Speaker => "Speaker",
        Kind::Microphone => "Microphone",
        Kind::Gamepad => "Controller",
        Kind::Keyboard => "Keyboard",
        Kind::Mouse => "Mouse",
        Kind::Tablet => "Tablet",
        Kind::Phone => "Phone",
        Kind::Computer => "Computer",
        Kind::Camera => "Camera",
        Kind::Printer => "Printer",
        Kind::Watch => "Watch",
        Kind::Other => "",
    }
}

fn about(d: &Device, st: &State) -> String {
    if let Some((_, why)) = st.failed.as_ref().filter(|(p, _)| *p == d.path) {
        return why.clone();
    }
    let mut v = vec![kind_name(d.kind).to_owned()];
    v.push(match (d.busy, d.connected) {
        (Some(Busy::Pairing), _) => "Pairing…".into(),
        (Some(Busy::Connecting), _) => "Connecting…".into(),
        (Some(Busy::Disconnecting), _) => "Disconnecting…".into(),
        (None, true) => "Connected".into(),
        (None, false) => String::new(),
    });
    if let Some(n) = d.battery.filter(|_| d.connected) {
        v.push(format!("Battery {n} %"));
    }
    v.retain(|s| !s.is_empty());
    v.join(" · ")
}

fn devices(app: &Rc<App>, st: &State, b: &gtk::Box) {
    if !st.on() || st.devices.is_empty() {
        let t = if st.on() { "No devices yet" } else { "Bluetooth is off" };
        b.append(&row(t, "", &text("", "set-desc")));
        return;
    }
    for d in &st.devices {
        let open = app.bluetooth.open.borrow().as_ref() == Some(&d.path);
        let right = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let p = d.path.clone();
        right.append(&match (d.busy, d.connected) {
            (Some(Busy::Disconnecting), _) => button("DISCONNECT", "btn-outline", || {}),
            (Some(_), _) => button("CANCEL", "btn-outline", act(app, move |_, b| b.stop(&p))),
            (None, true) => button("DISCONNECT", "btn-outline", act(app, move |_, b| b.disconnect_device(&p))),
            (None, false) => button("CONNECT", "btn-outline", act(app, move |_, b| b.connect_device(&p))),
        });
        let (p, address) = (d.path.clone(), d.address.clone());
        right.append(&button(if open { "CLOSE" } else { "DETAILS" }, "btn-outline", act(app, move |a, _| {
            *a.bluetooth.open.borrow_mut() = (!open).then(|| p.clone());
            a.bluetooth.sound.take();
            if !open {
                look_for_sound(a, &address);
            }
        })));
        b.append(&row(&d.name, &about(d, st), &right));
        if open {
            details(app, d, b);
        }
    }
}

fn look_for_sound(app: &Rc<App>, address: &str) {
    let weak = Rc::downgrade(app);
    sound::find(address, move |s| {
        if let Some(a) = weak.upgrade() {
            *a.bluetooth.sound.borrow_mut() = s;
            a.bluetooth.live.refresh();
        }
    });
}

fn details(app: &Rc<App>, d: &Device, b: &gtk::Box) {
    let sub = |w: gtk::Widget| {
        w.add_css_class("set-sub");
        b.append(&w);
    };
    let p = d.path.clone();
    sub(row("Name", "Only here. Empty for the device's own.", &name_field(app, &d.name, move |b, v| b.rename_device(&p, v))));
    let p = d.path.clone();
    sub(row("Connect by itself", "Otherwise it asks every time.", &switch(app, d.trusted, move |b, v| b.trust(&p, v))));
    if let Some(s) = app.bluetooth.sound.borrow().as_ref().filter(|_| d.connected) {
        let (weak, address, s2) = (Rc::downgrade(app), d.address.clone(), s.clone());
        let pick = segmented(
            &choices(&[("music", "SOUND QUALITY"), ("call", "MICROPHONE")]),
            if s.call_on { "call" } else { "music" },
            move |v| {
                s2.choose(v == "call");
                let (weak, address) = (weak.clone(), address.clone());
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
                    if let Some(a) = weak.upgrade() {
                        look_for_sound(&a, &address);
                    }
                });
            },
        );
        sub(row("Use for", "Most headphones sound worse while their microphone is on.", &pick));
    }
    let p = d.path.clone();
    sub(row("Forget this device", "It has to be paired again afterwards.", &button("FORGET", "btn-outline", act(app, move |_, b| b.forget(&p)))));
}

fn new_devices(app: &Rc<App>, st: &State, b: &gtk::Box) {
    let searching = app.bluetooth.searching.get() && st.on();
    let go = button(if searching { "STOP" } else { "ADD DEVICE" }, "btn-outline", act(app, move |a, b| {
        a.bluetooth.searching.set(!searching);
        b.clear_failure();
        b.search(!searching);
    }));
    go.set_sensitive(st.on());
    let hint = if searching { "Put the device into pairing mode." } else { "" };
    b.append(&row(if searching { "Looking for devices…" } else { "Add a device" }, hint, &go));
    for d in st.found.iter().filter(|d| searching || d.busy.is_some()) {
        let p = d.path.clone();
        let x = match d.busy {
            Some(_) => button("CANCEL", "btn-outline", act(app, move |_, b| b.stop(&p))),
            None => button("PAIR", "btn-outline", act(app, move |_, b| b.pair(&p))),
        };
        b.append(&row(&d.name, &about(d, st), &x));
    }
}
