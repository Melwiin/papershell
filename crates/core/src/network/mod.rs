//! The network, through NetworkManager.
//!
//! [`Network`] keeps a [`State`] that listeners hear about, and does what people
//! ask for. Passwords go straight to NetworkManager, which stores them.

pub mod agent;
pub mod model;
pub mod profile;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use gtk::{gio, glib, prelude::*};

use crate::bus::{self, Objects, Signal};
use model::*;

pub use model::{Connectivity, Link, Security, State};

/// Connecting to something, as asked here.
struct Attempt {
    ssid: Vec<u8>,
    /// The profile made for it. Forgotten again if it doesn't work.
    created: Option<String>,
    /// The device has begun.
    begun: bool,
}

type Listener = Box<dyn Fn(&State)>;

pub struct Network {
    objects: Rc<Objects>,
    saved: RefCell<HashMap<String, Settings>>,
    fetching: RefCell<HashSet<String>>,
    state: RefCell<State>,
    attempt: RefCell<Option<Attempt>>,
    failed: RefCell<Option<(Vec<u8>, String)>>,
    listeners: RefCell<Vec<Rc<Listener>>>,
}

fn section(pairs: Vec<(&str, glib::Variant)>) -> Props {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

type Props = bus::Props;

impl Network {
    pub fn start(conn: &gio::DBusConnection) -> Rc<Self> {
        Rc::new_cyclic(|weak: &Weak<Network>| {
            let (w1, w2) = (weak.clone(), weak.clone());
            Network {
                objects: Objects::start(
                    conn,
                    NM,
                    "/org/freedesktop",
                    move || {
                        if let Some(n) = w1.upgrade() {
                            n.fetch();
                            n.update();
                        }
                    },
                    move |s| {
                        if let Some(n) = w2.upgrade() {
                            n.signal(s);
                        }
                    },
                ),
                saved: RefCell::default(),
                fetching: RefCell::default(),
                state: RefCell::default(),
                attempt: RefCell::default(),
                failed: RefCell::default(),
                listeners: RefCell::default(),
            }
        })
    }

    pub fn conn(&self) -> &gio::DBusConnection {
        &self.objects.conn
    }

    /// NetworkManager's unique name on the bus.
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

    fn update(&self) {
        let mut st = read(&self.objects.tree(), &self.saved.borrow(), self.objects.running());
        st.failed = self.failed.borrow().clone();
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

    // ───────────── Saved connections ─────────────

    /// The saved connections' settings aren't properties; ask for new ones.
    fn fetch(self: &Rc<Self>) {
        let known: Vec<String> =
            self.objects.tree().iter().filter(|(_, o)| o.contains_key(CONNECTION)).map(|(p, _)| p.clone()).collect();
        self.saved.borrow_mut().retain(|p, _| known.contains(p));
        for p in known {
            if !self.saved.borrow().contains_key(&p) {
                self.fetch_one(p);
            }
        }
    }

    fn fetch_one(self: &Rc<Self>, path: String) {
        if !self.fetching.borrow_mut().insert(path.clone()) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(n) = weak.upgrade() else { return };
            let r = n.settings(&path).await;
            n.fetching.borrow_mut().remove(&path);
            if let Ok(s) = r {
                n.saved.borrow_mut().insert(path, s);
                n.update();
            }
        });
    }

    /// A connection's settings, without passwords.
    pub async fn settings(&self, path: &str) -> Result<Settings, String> {
        let r = self.objects.call(path, CONNECTION, "GetSettings", None).await.map_err(|e| bus::message(&e))?;
        Ok(bus::interfaces(&r.child_value(0)))
    }

    // ───────────── What NetworkManager reports ─────────────

    fn signal(self: &Rc<Self>, s: &Signal) {
        match (s.interface, s.member) {
            (CONNECTION, "Updated") => self.fetch_one(s.path.to_owned()),
            (DEVICE, "StateChanged") => {
                let wifi = self.state.borrow().wifi.as_ref().is_some_and(|w| w.path == s.path);
                if let Some((new, _, why)) = s.args.get::<(u32, u32, u32)>().filter(|_| wifi) {
                    self.progress(new, why);
                }
            }
            _ => {}
        }
    }

    fn progress(self: &Rc<Self>, new: u32, why: u32) {
        let mut a = self.attempt.borrow_mut();
        let Some(attempt) = a.as_mut() else { return };
        match new {
            40..=90 => attempt.begun = true,
            100 if attempt.begun => *a = None,
            // Failed, or (without a word) back to nothing.
            120 | 30 if attempt.begun => {
                let gone = a.take().expect("attempt");
                drop(a);
                if new == 120 {
                    *self.failed.borrow_mut() = Some((gone.ssid, reason(why).to_owned()));
                }
                if let Some(path) = gone.created {
                    self.forget(&path);
                }
                self.update();
            }
            _ => {}
        }
    }

    fn fail(&self, ssid: &[u8], why: &str) {
        *self.failed.borrow_mut() = Some((ssid.to_vec(), why.to_owned()));
        self.update();
    }

    pub fn clear_failure(&self) {
        if self.failed.take().is_some() {
            self.update();
        }
    }

    // ───────────── Doing things ─────────────

    fn spawn<F: Future<Output = Result<(), glib::Error>> + 'static>(
        self: &Rc<Self>,
        what: &'static str,
        f: impl FnOnce(Rc<Objects>) -> F,
    ) {
        let job = f(self.objects.clone());
        glib::spawn_future_local(async move {
            if let Err(e) = job.await {
                eprintln!("papershell: network: {what}: {}", bus::message(&e));
            }
        });
    }

    pub fn set_wifi(self: &Rc<Self>, on: bool) {
        self.spawn("switching Wi-Fi", move |o| async move { o.set(MANAGER, NM, "WirelessEnabled", &on.to_variant()).await });
    }

    /// Look for networks. NetworkManager refuses when it has just done so; fine.
    pub fn scan(self: &Rc<Self>) {
        let Some(w) = self.state.borrow().wifi.clone() else { return };
        let o = self.objects.clone();
        glib::spawn_future_local(async move {
            let args = (Props::new(),).to_variant();
            let _ = o.call(&w.path, WIRELESS, "RequestScan", Some(args)).await;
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

    // ───────────── Saved connections ─────────────

    /// What's known of a saved connection, without its password.
    pub fn saved(&self, path: &str) -> Option<Settings> {
        self.saved.borrow().get(path).cloned()
    }

    /// Change a saved connection. `keep`: for good, not only until NetworkManager restarts.
    pub async fn change(&self, path: &str, s: Settings, keep: bool) -> Result<(), String> {
        let flags: u32 = if keep { 1 } else { 2 };
        let args = (s, flags, Props::new()).to_variant();
        self.objects.call(path, CONNECTION, "Update2", Some(args)).await.map(drop).map_err(|e| bus::message(&e))
    }

    /// If the connection is in use, start it again with its new settings.
    pub async fn reapply(&self, path: &str) -> Result<(), String> {
        let Some(device) = self.state.borrow().used_by(path) else { return Ok(()) };
        let args = (bus::path(path), bus::path(&device), bus::path("/")).to_variant();
        self.objects.call(MANAGER, NM, "ActivateConnection", Some(args)).await.map(drop).map_err(|e| bus::message(&e))
    }

    /// Put things back right now, whatever it takes: the program is about to end.
    pub fn restore_blocking(&self, path: &str, s: Settings) {
        let device = self.state.borrow().used_by(path);
        let call = |at: &str, iface: &str, method: &str, args: glib::Variant| {
            let flags = gio::DBusCallFlags::NONE;
            let r = self.conn().call_sync(Some(NM), at, iface, method, Some(&args), None, flags, 5000, gio::Cancellable::NONE);
            if let Err(e) = r {
                eprintln!("papershell: network: {method}: {}", bus::message(&e));
            }
        };
        call(path, CONNECTION, "Update2", (s, 1u32, Props::new()).to_variant());
        if let Some(d) = device {
            call(MANAGER, NM, "ActivateConnection", (bus::path(path), bus::path(&d), bus::path("/")).to_variant());
        }
    }

    pub async fn password(&self, path: &str) -> Result<String, String> {
        let args = ("802-11-wireless-security",).to_variant();
        let r = self.objects.call(path, CONNECTION, "GetSecrets", Some(args)).await.map_err(|e| bus::message(&e))?;
        bus::interfaces(&r.child_value(0))
            .get("802-11-wireless-security")
            .and_then(|s| bus::get::<String>(s, "psk"))
            .ok_or_else(|| "No password is stored.".into())
    }

    /// Connect to a network that hides its name.
    pub fn join_hidden(self: &Rc<Self>, name: &str, security: Security, password: &str) {
        let Some(wifi) = self.state.borrow().wifi.clone() else { return };
        let ssid = name.as_bytes().to_vec();
        *self.failed.borrow_mut() = None;
        *self.attempt.borrow_mut() = Some(Attempt { ssid: ssid.clone(), created: None, begun: false });
        let args = (profile::hidden(name, security, password), bus::path(&wifi.path), bus::path("/")).to_variant();
        let me = self.clone();
        glib::spawn_future_local(async move {
            match me.objects.call(MANAGER, NM, "AddAndActivateConnection", Some(args)).await {
                Ok(r) => {
                    if let Some(a) = me.attempt.borrow_mut().as_mut().filter(|a| a.ssid == ssid) {
                        a.created = r.child_value(0).str().map(str::to_owned);
                    }
                }
                Err(e) => {
                    me.attempt.borrow_mut().take_if(|a| a.ssid == ssid);
                    me.fail(&ssid, &bus::message(&e));
                }
            }
        });
        self.update();
    }

    /// Connect to a network in range. `password`: for a new one, or instead of the saved one.
    pub fn join(self: &Rc<Self>, ssid: &[u8], password: Option<&str>) {
        let st = self.state.borrow();
        let (Some(wifi), Some(net)) = (st.wifi.clone(), st.network(ssid).cloned()) else { return };
        drop(st);
        *self.failed.borrow_mut() = None;
        *self.attempt.borrow_mut() = Some(Attempt { ssid: ssid.to_vec(), created: None, begun: false });
        let password = password.map(str::to_owned);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(n) = weak.upgrade() else { return };
            match n.activate(&wifi, &net, password).await {
                Ok(created) => {
                    if let Some(a) = n.attempt.borrow_mut().as_mut().filter(|a| a.ssid == net.ssid) {
                        a.created = created;
                    }
                }
                Err(e) => {
                    n.attempt.borrow_mut().take_if(|a| a.ssid == net.ssid);
                    n.fail(&net.ssid, &e);
                }
            }
        });
        self.update();
    }

    /// Returns the profile that had to be made.
    async fn activate(
        &self,
        wifi: &Wifi,
        net: &model::Network,
        password: Option<String>,
    ) -> Result<Option<String>, String> {
        let text = |e: glib::Error| bus::message(&e);
        let (device, ap) = (bus::path(&wifi.path), bus::path(&net.access_point));
        if let Some(saved) = &net.saved {
            if let Some(p) = password {
                let mut s = self.settings(saved).await?;
                s.insert("802-11-wireless-security".into(), secrets(net.security, &p));
                self.objects.call(saved, CONNECTION, "Update", Some((s,).to_variant())).await.map_err(text)?;
            }
            let args = (bus::path(saved), device, ap).to_variant();
            self.objects.call(MANAGER, NM, "ActivateConnection", Some(args)).await.map_err(text)?;
            return Ok(None);
        }
        let mut s = Settings::from([
            ("connection".into(), section(vec![("id", net.name.to_variant())])),
            ("802-11-wireless".into(), section(vec![("ssid", net.ssid.to_variant())])),
        ]);
        if net.security != Security::Open {
            s.insert("802-11-wireless-security".into(), secrets(net.security, password.as_deref().unwrap_or("")));
        }
        let args = (s, device, ap).to_variant();
        let r = self.objects.call(MANAGER, NM, "AddAndActivateConnection", Some(args)).await.map_err(text)?;
        Ok(r.child_value(0).str().map(str::to_owned))
    }

    /// Leave the network, or stop trying to join one.
    pub fn leave(self: &Rc<Self>) {
        let Some(active) = self.state.borrow().wifi.as_ref().and_then(|w| w.active.clone()) else { return };
        let gone = self.attempt.take();
        if let Some(path) = gone.and_then(|a| a.created) {
            return self.forget(&path);
        }
        self.spawn("disconnecting", move |o| async move {
            let args = (bus::path(&active.path),).to_variant();
            o.call(MANAGER, NM, "DeactivateConnection", Some(args)).await.map(drop)
        });
    }

    /// Delete a saved connection.
    pub fn forget(self: &Rc<Self>, path: &str) {
        let path = path.to_owned();
        self.spawn("forgetting", move |o| async move { o.call(&path, CONNECTION, "Delete", None).await.map(drop) });
    }
}

fn secrets(security: Security, password: &str) -> Props {
    let mut p = Props::new();
    if let Some(k) = security.key_mgmt() {
        p.insert("key-mgmt".into(), k.to_variant());
    }
    if security.needs_password() {
        let key = if security == Security::Wep { "wep-key0" } else { "psk" };
        p.insert(key.into(), password.to_variant());
    }
    p
}
