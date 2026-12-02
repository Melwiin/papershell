//! What the stand-ins for system services share: a tree of objects served over
//! a private bus the way an ObjectManager does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

use gtk::glib::variant::ObjectPath;
use gtk::{gio, glib, prelude::*};
use papershell_core::bus::{self, Props, Tree};

const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";

pub struct Service {
    pub conn: gio::DBusConnection,
    /// Where the ObjectManager is.
    root: &'static str,
    pub tree: RefCell<Tree>,
    pub objects: RefCell<HashMap<String, Vec<gio::RegistrationId>>>,
    name: RefCell<Option<gio::OwnerId>>,
}

pub fn p(path: &str) -> ObjectPath {
    bus::path(path)
}

pub fn props(pairs: Vec<(&str, glib::Variant)>) -> Props {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

impl Service {
    pub fn new(conn: &gio::DBusConnection, root: &'static str) -> Self {
        Service {
            conn: conn.clone(),
            root,
            tree: RefCell::default(),
            objects: RefCell::default(),
            name: RefCell::default(),
        }
    }

    pub fn own(&self, name: &str) {
        let flags = gio::BusNameOwnerFlags::NONE;
        let id = gio::bus_own_name_on_connection(&self.conn, name, flags, |_, _| {}, |_, _| {});
        *self.name.borrow_mut() = Some(id);
    }

    /// The service stops.
    pub fn disown(&self) {
        if let Some(id) = self.name.take() {
            gio::bus_unown_name(id);
        }
    }

    pub fn emit(&self, path: &str, iface: &str, signal: &str, args: glib::Variant) {
        self.conn.emit_signal(None, path, iface, signal, Some(&args)).expect("emit");
    }

    pub fn put(&self, path: &str, iface: &str, props: Props) {
        self.tree.borrow_mut().entry(path.into()).or_default().insert(iface.into(), props);
    }

    /// Put an object there and say so.
    pub fn add(&self, path: &str, iface: &str, props: Props) {
        self.put(path, iface, props.clone());
        let ifaces = HashMap::from([(iface.to_owned(), props)]);
        self.emit(self.root, MANAGER, "InterfacesAdded", (p(path), ifaces).to_variant());
    }

    pub fn remove(&self, path: &str) {
        let gone = self.tree.borrow_mut().remove(path).unwrap_or_default();
        let gone: Vec<String> = gone.into_keys().collect();
        self.emit(self.root, MANAGER, "InterfacesRemoved", (p(path), gone).to_variant());
    }

    pub fn set(&self, path: &str, iface: &str, changes: Vec<(&str, glib::Variant)>) {
        let changes = props(changes);
        let mut t = self.tree.borrow_mut();
        let Some(props) = t.get_mut(path).and_then(|o| o.get_mut(iface)) else { return };
        props.extend(changes.clone());
        drop(t);
        let args = (iface, changes, Vec::<String>::new()).to_variant();
        self.emit(path, "org.freedesktop.DBus.Properties", "PropertiesChanged", args);
    }

    pub fn get<T: glib::variant::FromVariant>(&self, path: &str, iface: &str, key: &str) -> Option<T> {
        bus::get(self.tree.borrow().get(path)?.get(iface)?, key)
    }

    /// The answer to GetManagedObjects.
    pub fn managed(&self) -> glib::Variant {
        let t: HashMap<ObjectPath, HashMap<String, Props>> =
            self.tree.borrow().iter().map(|(k, v)| (p(k), v.clone())).collect();
        (t,).to_variant()
    }

    pub fn keep(&self, path: &str, id: gio::RegistrationId) {
        self.objects.borrow_mut().entry(path.into()).or_default().push(id);
    }

    pub fn unexport(&self, path: &str) {
        for id in self.objects.borrow_mut().remove(path).unwrap_or_default() {
            let _ = self.conn.unregister_object(id);
        }
    }
}

/// A private bus for the test; gone when dropped.
pub struct Bus {
    child: std::process::Child,
    pub address: String,
}

impl Bus {
    pub fn start() -> Bus {
        use std::io::{BufRead, BufReader};
        let mut child = std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("dbus-daemon");
        let mut address = String::new();
        BufReader::new(child.stdout.take().expect("piped")).read_line(&mut address).expect("address");
        Bus { child, address: address.trim().to_owned() }
    }

    pub fn connect(&self) -> gio::DBusConnection {
        let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
        gio::DBusConnection::for_address_sync(&self.address, flags, None, gio::Cancellable::NONE).expect("connect")
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run the main loop until `done`, or fail after a few seconds.
pub fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(std::time::Instant::now() < end, "waiting for: {what}");
        while glib::MainContext::default().iteration(false) {}
        std::thread::sleep(Duration::from_millis(2));
    }
}
