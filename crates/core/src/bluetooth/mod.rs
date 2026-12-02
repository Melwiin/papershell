//! Bluetooth, through BlueZ.
//!
//! [`Bluetooth`] keeps a [`State`] that listeners hear about, and does what people
//! ask for. Questions while pairing come through [`agent`].

pub mod agent;
pub mod model;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::rc::{Rc, Weak};

use gtk::{gio, glib, prelude::*};

use crate::bus::{self, Objects};
use model::*;

pub use model::{Adapter, Busy, Device, Kind, State};

/// How the service is started, now and with the computer. Asks for a password, once.
const START: [&str; 5] = ["pkexec", "systemctl", "enable", "--now", "bluetooth.service"];

type Listener = Box<dyn Fn(&State)>;

pub struct Bluetooth {
    objects: Rc<Objects>,
    start_command: Vec<String>,
    /// Is there a chip? Asked while the service isn't running.
    hardware: Box<dyn Fn() -> bool>,
    starting: Cell<bool>,
    /// Switch on as soon as there's an adapter.
    wanted: Cell<bool>,
    started_here: Cell<bool>,
    busy: RefCell<HashMap<String, Busy>>,
    /// Stopped by the user; what goes wrong then is no failure.
    stopped: RefCell<Vec<String>>,
    failed: RefCell<Option<(String, String)>>,
    problem: RefCell<Option<String>>,
    state: RefCell<State>,
    listeners: RefCell<Vec<Rc<Listener>>>,
}

fn chip() -> bool {
    std::fs::read_dir("/sys/class/bluetooth")
        .is_ok_and(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("hci")))
}

impl Bluetooth {
    pub fn start(conn: &gio::DBusConnection) -> Rc<Self> {
        Self::start_with(conn, chip, &START)
    }

    pub fn start_with(conn: &gio::DBusConnection, hardware: impl Fn() -> bool + 'static, command: &[&str]) -> Rc<Self> {
        let b = Rc::new_cyclic(|weak: &Weak<Bluetooth>| {
            let weak = weak.clone();
            Bluetooth {
                objects: Objects::start(
                    conn,
                    BLUEZ,
                    "/",
                    move || {
                        if let Some(b) = weak.upgrade() {
                            b.changed();
                        }
                    },
                    |_| {},
                ),
                start_command: command.iter().map(|s| s.to_string()).collect(),
                hardware: Box::new(hardware),
                starting: Cell::new(false),
                wanted: Cell::new(false),
                started_here: Cell::new(false),
                busy: RefCell::default(),
                stopped: RefCell::default(),
                failed: RefCell::default(),
                problem: RefCell::default(),
                state: RefCell::default(),
                listeners: RefCell::default(),
            }
        });
        b.update();
        b
    }

    pub fn conn(&self) -> &gio::DBusConnection {
        &self.objects.conn
    }

    /// BlueZ's unique name on the bus.
    pub fn owner(&self) -> Option<String> {
        self.objects.owner()
    }

    pub fn state(&self) -> State {
        self.state.borrow().clone()
    }

    /// Hear the state now and whenever it changes.
    pub fn connect(&self, f: impl Fn(&State) + 'static) {
        f(&self.state());
        self.listeners.borrow_mut().push(Rc::new(Box::new(f)));
    }

    fn changed(self: &Rc<Self>) {
        self.update();
        if self.wanted.get() && self.state.borrow().adapter.is_some() {
            self.wanted.set(false);
            self.set_on(true);
        }
    }

    /// Look again (the chip itself doesn't announce itself without the service).
    pub fn update(&self) {
        let mut st = read(&self.objects.tree(), &self.busy.borrow(), self.objects.running());
        st.hardware = st.adapter.is_some() || (self.hardware)();
        st.starting = self.starting.get();
        st.failed = self.failed.borrow().clone();
        st.problem = self.problem.borrow().clone();
        if *self.state.borrow() == st {
            return;
        }
        *self.state.borrow_mut() = st.clone();
        // A listener may add another one.
        let all = self.listeners.borrow().clone();
        for f in all {
            f(&st);
        }
    }

    pub fn clear_failure(&self) {
        let problem = self.problem.take().is_some();
        if self.failed.take().is_some() || problem {
            self.update();
        }
    }

    // ───────────── Bluetooth itself ─────────────

    /// Start the service and have it start with the computer.
    pub fn start_service(self: &Rc<Self>) {
        if self.starting.replace(true) {
            return;
        }
        self.started_here.set(true);
        *self.problem.borrow_mut() = None;
        self.update();
        let me = self.clone();
        glib::spawn_future_local(async move {
            let argv: Vec<&OsStr> = me.start_command.iter().map(OsStr::new).collect();
            let ok = match gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
                Ok(p) => p.wait_check_future().await.map_err(|_| p.has_exited().then(|| p.exit_status())),
                Err(e) => {
                    eprintln!("papershell: starting Bluetooth: {e}");
                    Err(None)
                }
            };
            me.starting.set(false);
            match ok {
                Ok(()) => me.wanted.set(true),
                // Dismissed at the password prompt.
                Err(Some(126)) => {}
                Err(_) => *me.problem.borrow_mut() = Some("The Bluetooth service didn't start.".into()),
            }
            me.update();
            me.changed();
        });
    }

    /// The service was started from here, by hand.
    pub fn started_here(&self) -> bool {
        self.started_here.get()
    }

    pub fn set_on(self: &Rc<Self>, on: bool) {
        let Some(a) = self.state.borrow().adapter.clone() else { return };
        *self.problem.borrow_mut() = None;
        let me = self.clone();
        glib::spawn_future_local(async move {
            let value = on.to_variant();
            let set = || me.objects.set(&a.path, ADAPTER, "Powered", &value);
            let mut r = set().await;
            // Blocked in software (airplane mode): asking for it lifts that.
            if on && r.as_ref().is_err_and(|e| error_name(e).ends_with(".Blocked") || bus::message(e).contains("rfkill")) {
                let argv = [OsStr::new("rfkill"), OsStr::new("unblock"), OsStr::new("bluetooth")];
                if let Ok(p) = gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
                    let _ = p.wait_future().await;
                    glib::timeout_future(std::time::Duration::from_millis(500)).await;
                    r = set().await;
                }
            }
            if let Err(e) = r {
                *me.problem.borrow_mut() = explain(&error_name(&e), &bus::message(&e));
                me.update();
            }
        });
    }

    /// Tell listeners again, though nothing changed (a setting of ours did).
    pub fn poke(&self) {
        let st = self.state();
        let all = self.listeners.borrow().clone();
        for f in all {
            f(&st);
        }
    }

    fn set(self: &Rc<Self>, path: &str, interface: &'static str, property: &'static str, value: glib::Variant) {
        let (me, path) = (self.clone(), path.to_owned());
        glib::spawn_future_local(async move {
            if let Err(e) = me.objects.set(&path, interface, property, &value).await {
                *me.problem.borrow_mut() = explain(&error_name(&e), &bus::message(&e));
                me.update();
            }
        });
    }

    /// The computer's name, as others see it. Empty: its host name.
    pub fn rename(self: &Rc<Self>, name: &str) {
        if let Some(a) = self.state().adapter {
            self.set(&a.path, ADAPTER, "Alias", name.trim().to_variant());
        }
    }

    /// Let others find this computer (BlueZ ends it after three minutes).
    pub fn set_visible(self: &Rc<Self>, on: bool) {
        if let Some(a) = self.state().adapter {
            self.set(&a.path, ADAPTER, "Discoverable", on.to_variant());
        }
    }

    /// Empty: the device's own name.
    pub fn rename_device(self: &Rc<Self>, path: &str, name: &str) {
        self.set(path, DEVICE, "Alias", name.trim().to_variant());
    }

    /// May the device connect by itself?
    pub fn trust(self: &Rc<Self>, path: &str, on: bool) {
        self.set(path, DEVICE, "Trusted", on.to_variant());
    }

    /// Look for new devices, or stop. Ends by itself when this program does.
    pub fn search(self: &Rc<Self>, on: bool) {
        let Some(a) = self.state.borrow().adapter.clone() else { return };
        let o = self.objects.clone();
        glib::spawn_future_local(async move {
            let method = if on { "StartDiscovery" } else { "StopDiscovery" };
            // Already so: fine.
            let _ = o.call(&a.path, ADAPTER, method, None).await;
        });
    }

    // ───────────── Devices ─────────────

    /// Do something with a device, and remember how it went.
    fn work<F: Future<Output = Result<(), glib::Error>> + 'static>(
        self: &Rc<Self>,
        path: &str,
        what: Busy,
        f: impl FnOnce(Rc<Objects>, String) -> F,
    ) {
        if self.busy.borrow().contains_key(path) {
            return;
        }
        self.busy.borrow_mut().insert(path.to_owned(), what);
        self.stopped.borrow_mut().retain(|p| p != path);
        self.failed.take();
        self.update();
        let job = f(self.objects.clone(), path.to_owned());
        let (me, path) = (self.clone(), path.to_owned());
        glib::spawn_future_local(async move {
            let r = job.await;
            me.busy.borrow_mut().remove(&path);
            let stopped = me.stopped.borrow().contains(&path);
            if let Err(e) = r {
                if let Some(why) = explain(&error_name(&e), &bus::message(&e)).filter(|_| !stopped) {
                    *me.failed.borrow_mut() = Some((path, why));
                }
            }
            me.update();
        });
    }

    pub fn connect_device(self: &Rc<Self>, path: &str) {
        self.work(path, Busy::Connecting, |o, p| async move { connect(&o, &p).await });
    }

    pub fn disconnect_device(self: &Rc<Self>, path: &str) {
        self.work(path, Busy::Disconnecting, |o, p| async move { o.call(&p, DEVICE, "Disconnect", None).await.map(drop) });
    }

    /// Pair, trust (so it may reconnect by itself) and connect.
    pub fn pair(self: &Rc<Self>, path: &str) {
        self.work(path, Busy::Pairing, |o, p| async move {
            match o.call_for(&p, DEVICE, "Pair", None, 120_000).await {
                Err(e) if !error_name(&e).ends_with(".AlreadyExists") => return Err(e),
                _ => {}
            }
            o.set(&p, DEVICE, "Trusted", &true.to_variant()).await?;
            connect(&o, &p).await
        });
    }

    /// Stop pairing or connecting.
    pub fn stop(self: &Rc<Self>, path: &str) {
        let Some(busy) = self.busy.borrow().get(path).copied() else { return };
        self.stopped.borrow_mut().push(path.to_owned());
        let method = if busy == Busy::Pairing { "CancelPairing" } else { "Disconnect" };
        let (o, path) = (self.objects.clone(), path.to_owned());
        glib::spawn_future_local(async move {
            let _ = o.call(&path, DEVICE, method, None).await;
        });
    }

    /// Unpair.
    pub fn forget(self: &Rc<Self>, path: &str) {
        let Some(a) = self.state.borrow().adapter.clone() else { return };
        self.clear_failure();
        let (o, p) = (self.objects.clone(), bus::path(path));
        glib::spawn_future_local(async move {
            if let Err(e) = o.call(&a.path, ADAPTER, "RemoveDevice", Some((p,).to_variant())).await {
                eprintln!("papershell: bluetooth: forgetting: {}", bus::message(&e));
            }
        });
    }
}

async fn connect(o: &Objects, path: &str) -> Result<(), glib::Error> {
    match o.call(path, DEVICE, "Connect", None).await {
        Err(e) if !error_name(&e).ends_with(".AlreadyConnected") => Err(e),
        _ => Ok(()),
    }
}

fn error_name(e: &glib::Error) -> String {
    gio::DBusError::remote_error(e).map(|s| s.to_string()).unwrap_or_default()
}
