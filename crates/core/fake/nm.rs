//! A stand-in for NetworkManager on a private bus: one cable, one Wi-Fi card, a
//! few networks. Included by tests with `#[path]`; never talks to the real one.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib::variant::ObjectPath;
use gtk::{gio, glib, prelude::*};
use papershell_core::bus::{self, Props, Tree};
use papershell_core::network::model::*;

pub const WIFI: &str = "/org/freedesktop/NetworkManager/Devices/2";
pub const CABLE: &str = "/org/freedesktop/NetworkManager/Devices/1";
const ACTIVE_PATH: &str = "/org/freedesktop/NetworkManager/ActiveConnection/2";
const WIFI_IP: &str = "/org/freedesktop/NetworkManager/IP4Config/2";
const AGENT: &str = "org.freedesktop.NetworkManager.SecretAgent";

const XML: &str = r#"<node>
<interface name="org.freedesktop.DBus.ObjectManager">
  <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
</interface>
<interface name="org.freedesktop.NetworkManager">
  <property name="WirelessEnabled" type="b" access="readwrite"/>
  <method name="ActivateConnection">
    <arg type="o" direction="in"/><arg type="o" direction="in"/><arg type="o" direction="in"/><arg type="o" direction="out"/>
  </method>
  <method name="AddAndActivateConnection">
    <arg type="a{sa{sv}}" direction="in"/><arg type="o" direction="in"/><arg type="o" direction="in"/>
    <arg type="o" direction="out"/><arg type="o" direction="out"/>
  </method>
  <method name="DeactivateConnection"><arg type="o" direction="in"/></method>
</interface>
<interface name="org.freedesktop.NetworkManager.AgentManager">
  <method name="Register"><arg type="s" direction="in"/></method>
</interface>
<interface name="org.freedesktop.NetworkManager.Device.Wireless">
  <method name="RequestScan"><arg type="a{sv}" direction="in"/></method>
</interface>
<interface name="org.freedesktop.NetworkManager.Settings.Connection">
  <method name="GetSettings"><arg type="a{sa{sv}}" direction="out"/></method>
  <method name="Update"><arg type="a{sa{sv}}" direction="in"/></method>
  <method name="Delete"/>
</interface>
</node>"#;

pub struct FakeNm {
    conn: gio::DBusConnection,
    pub tree: RefCell<Tree>,
    /// What saved connections contain, passwords included.
    pub saved: RefCell<BTreeMap<String, Settings>>,
    /// The right password of each network.
    passwords: RefCell<HashMap<Vec<u8>, String>>,
    /// Networks that never answer.
    silent: RefCell<Vec<Vec<u8>>>,
    agent: RefCell<Option<String>>,
    pub scans: RefCell<u32>,
    next: RefCell<u32>,
    objects: RefCell<HashMap<String, Vec<gio::RegistrationId>>>,
    _name: RefCell<Option<gio::OwnerId>>,
}

fn p(path: &str) -> ObjectPath {
    bus::path(path)
}

fn props(pairs: Vec<(&str, glib::Variant)>) -> Props {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn paths(list: &[&str]) -> glib::Variant {
    list.iter().map(|x| p(x)).collect::<Vec<_>>().to_variant()
}

impl FakeNm {
    pub fn start(conn: &gio::DBusConnection) -> Rc<Self> {
        let f = Rc::new(FakeNm {
            conn: conn.clone(),
            tree: RefCell::default(),
            saved: RefCell::default(),
            passwords: RefCell::default(),
            silent: RefCell::default(),
            agent: RefCell::default(),
            scans: RefCell::new(0),
            next: RefCell::new(1),
            objects: RefCell::default(),
            _name: RefCell::default(),
        });
        f.put(MANAGER, NM, props(vec![
            ("Devices", paths(&[CABLE, WIFI])),
            ("ActiveConnections", paths(&["/org/freedesktop/NetworkManager/ActiveConnection/1"])),
            ("WirelessEnabled", true.to_variant()),
            ("WirelessHardwareEnabled", true.to_variant()),
            ("Connectivity", 4u32.to_variant()),
            ("ConnectivityCheckUri", "http://example.org".to_variant()),
        ]));
        f.put(CABLE, DEVICE, props(vec![
            ("Interface", "eth0".to_variant()),
            ("DeviceType", 1u32.to_variant()),
            ("State", 100u32.to_variant()),
            ("ActiveConnection", p("/org/freedesktop/NetworkManager/ActiveConnection/1").to_variant()),
            ("Ip4Config", p("/org/freedesktop/NetworkManager/IP4Config/1").to_variant()),
        ]));
        f.put(CABLE, WIRED, props(vec![("Speed", 1000u32.to_variant())]));
        f.put("/org/freedesktop/NetworkManager/ActiveConnection/1", ACTIVE, props(vec![
            ("Id", "Wired connection 1".to_variant()),
            ("Connection", p("/").to_variant()),
        ]));
        f.ip("/org/freedesktop/NetworkManager/IP4Config/1", "192.168.1.20");
        f.put(WIFI, DEVICE, props(vec![
            ("Interface", "wlan0".to_variant()),
            ("DeviceType", 2u32.to_variant()),
            ("State", 30u32.to_variant()),
            ("ActiveConnection", p("/").to_variant()),
            ("Ip4Config", p("/").to_variant()),
        ]));
        f.put(WIFI, WIRELESS, props(vec![
            ("AccessPoints", paths(&[])),
            ("ActiveAccessPoint", p("/").to_variant()),
            ("Bitrate", 0u32.to_variant()),
            ("LastScan", 0i64.to_variant()),
        ]));
        f.export(MANAGER, NM);
        f.export("/org/freedesktop", "org.freedesktop.DBus.ObjectManager");
        f.export("/org/freedesktop/NetworkManager/AgentManager", "org.freedesktop.NetworkManager.AgentManager");
        f.export(WIFI, WIRELESS);
        let id = gio::bus_own_name_on_connection(conn, NM, gio::BusNameOwnerFlags::NONE, |_, _| {}, |_, n| panic!("lost {n}"));
        *f._name.borrow_mut() = Some(id);
        f
    }

    fn put(&self, path: &str, iface: &str, props: Props) {
        self.tree.borrow_mut().entry(path.into()).or_default().insert(iface.into(), props);
    }

    fn ip(&self, path: &str, address: &str) {
        let data = vec![props(vec![("address", address.to_variant()), ("prefix", 24u32.to_variant())])].to_variant();
        self.add(path, "org.freedesktop.NetworkManager.IP4Config", props(vec![("AddressData", data)]));
    }

    fn emit(&self, path: &str, iface: &str, signal: &str, args: glib::Variant) {
        self.conn.emit_signal(None, path, iface, signal, Some(&args)).expect("emit");
    }

    /// Put an object there and say so.
    fn add(&self, path: &str, iface: &str, props: Props) {
        self.put(path, iface, props.clone());
        let ifaces = HashMap::from([(iface.to_owned(), props)]);
        self.emit("/org/freedesktop", "org.freedesktop.DBus.ObjectManager", "InterfacesAdded", (p(path), ifaces).to_variant());
    }

    fn remove(&self, path: &str, iface: &str) {
        self.tree.borrow_mut().remove(path);
        let args = (p(path), vec![iface]).to_variant();
        self.emit("/org/freedesktop", "org.freedesktop.DBus.ObjectManager", "InterfacesRemoved", args);
    }

    pub fn set(&self, path: &str, iface: &str, changes: Vec<(&str, glib::Variant)>) {
        let changes = props(changes);
        self.tree.borrow_mut().get_mut(path).and_then(|o| o.get_mut(iface)).expect(path).extend(changes.clone());
        let args = (iface, changes, Vec::<String>::new()).to_variant();
        self.emit(path, "org.freedesktop.DBus.Properties", "PropertiesChanged", args);
    }

    /// An access point. `rsn`: 0 open, 0x188 WPA2, 0x488 WPA3, 0x288 enterprise.
    pub fn access_point(&self, n: u32, ssid: &str, strength: u8, mhz: u32, rsn: u32) -> String {
        let path = format!("/org/freedesktop/NetworkManager/AccessPoint/{n}");
        self.add(&path, ACCESS_POINT, props(vec![
            ("Flags", u32::from(rsn != 0).to_variant()),
            ("WpaFlags", 0u32.to_variant()),
            ("RsnFlags", rsn.to_variant()),
            ("Ssid", ssid.as_bytes().to_vec().to_variant()),
            ("Frequency", mhz.to_variant()),
            ("Strength", strength.to_variant()),
        ]));
        let t = self.tree.borrow();
        let mut aps = bus::objects(&t[WIFI][WIRELESS], "AccessPoints");
        drop(t);
        aps.push(path.clone());
        let aps: Vec<&str> = aps.iter().map(String::as_str).collect();
        self.set(WIFI, WIRELESS, vec![("AccessPoints", paths(&aps))]);
        path
    }

    pub fn password(&self, ssid: &str, password: &str) {
        self.passwords.borrow_mut().insert(ssid.as_bytes().to_vec(), password.into());
    }

    pub fn silent(&self, ssid: &str) {
        self.silent.borrow_mut().push(ssid.as_bytes().to_vec());
    }

    /// A network that's been joined before.
    pub fn remember(self: &Rc<Self>, ssid: &str, psk: Option<&str>) -> String {
        let mut s = Settings::from([
            ("connection".into(), props(vec![("id", ssid.to_variant())])),
            ("802-11-wireless".into(), props(vec![("ssid", ssid.as_bytes().to_vec().to_variant())])),
        ]);
        if let Some(k) = psk {
            s.insert("802-11-wireless-security".into(), props(vec![("key-mgmt", "wpa-psk".to_variant()), ("psk", k.to_variant())]));
        }
        self.store(s)
    }

    fn store(self: &Rc<Self>, mut s: Settings) -> String {
        let n = self.next.replace_with(|n| *n + 1);
        let path = format!("/org/freedesktop/NetworkManager/Settings/{n}");
        // NetworkManager fills in the rest.
        let c = s.entry("connection".into()).or_default();
        c.insert("type".into(), "802-11-wireless".to_variant());
        c.insert("timestamp".into(), u64::from(n).to_variant());
        self.saved.borrow_mut().insert(path.clone(), s);
        self.export(&path, CONNECTION);
        self.add(&path, CONNECTION, props(vec![("Unsaved", false.to_variant())]));
        path
    }

    fn export(self: &Rc<Self>, path: &str, iface: &str) {
        let node = gio::DBusNodeInfo::for_xml(XML).expect("xml");
        let info = node.lookup_interface(iface).expect(iface);
        let (w1, w2, w3): (Weak<Self>, _, _) = (Rc::downgrade(self), Rc::downgrade(self), Rc::downgrade(self));
        let id = self
            .conn
            .register_object(path, &info)
            .method_call(move |_, sender, path, _, method, args, inv| {
                if let Some(f) = w1.upgrade() {
                    f.call(sender.unwrap_or_default(), path, method, &args, inv);
                }
            })
            .property(move |_, _, path, iface, name| w2.upgrade().expect("fake").tree.borrow()[path][iface][name].clone())
            .set_property(move |_, _, _, _, _, v| {
                let on = v.get::<bool>().expect("bool");
                if let Some(f) = w3.upgrade() {
                    f.set(MANAGER, NM, vec![("WirelessEnabled", on.to_variant())]);
                    f.down(if on { 30 } else { 20 });
                }
                true
            })
            .build()
            .expect("export");
        self.objects.borrow_mut().entry(path.into()).or_default().push(id);
    }

    fn call(self: &Rc<Self>, sender: &str, path: &str, method: &str, args: &glib::Variant, inv: gio::DBusMethodInvocation) {
        let text = |i: usize| args.child_value(i).str().unwrap_or_default().to_owned();
        match method {
            "GetManagedObjects" => {
                let t: HashMap<String, _> = self.tree.borrow().clone();
                let t: HashMap<ObjectPath, HashMap<String, Props>> = t.into_iter().map(|(k, v)| (p(&k), v)).collect();
                inv.return_value(Some(&(t,).to_variant()));
            }
            "Register" => {
                *self.agent.borrow_mut() = Some(sender.to_owned());
                inv.return_value(None);
            }
            "RequestScan" => {
                *self.scans.borrow_mut() += 1;
                inv.return_value(None);
                let weak = Rc::downgrade(self);
                glib::timeout_add_local_once(Duration::from_millis(150), move || {
                    let Some(f) = weak.upgrade() else { return };
                    let n = f.scans.borrow().to_owned();
                    f.set(WIFI, WIRELESS, vec![("LastScan", i64::from(n).to_variant())]);
                });
            }
            "ActivateConnection" => {
                inv.return_value(Some(&(p(ACTIVE_PATH),).to_variant()));
                self.activate(text(0), text(2));
            }
            "AddAndActivateConnection" => {
                let path = self.store(bus::interfaces(&args.child_value(0)));
                inv.return_value(Some(&(p(&path), p(ACTIVE_PATH)).to_variant()));
                self.activate(path, text(2));
            }
            "DeactivateConnection" => {
                inv.return_value(None);
                self.down(30);
            }
            "GetSettings" => {
                let mut s = self.saved.borrow()[path].clone();
                if let Some(sec) = s.get_mut("802-11-wireless-security") {
                    sec.remove("psk");
                }
                inv.return_value(Some(&(s,).to_variant()));
            }
            "Update" => {
                self.saved.borrow_mut().insert(path.to_owned(), bus::interfaces(&args.child_value(0)));
                inv.return_value(None);
                self.emit(path, CONNECTION, "Updated", ().to_variant());
            }
            "Delete" => {
                inv.return_value(None);
                self.saved.borrow_mut().remove(path);
                for id in self.objects.borrow_mut().remove(path).unwrap_or_default() {
                    let _ = self.conn.unregister_object(id);
                }
                self.remove(path, CONNECTION);
                let used = self.tree.borrow().get(ACTIVE_PATH).and_then(|o| bus::object(&o[ACTIVE], "Connection"));
                if used.as_deref() == Some(path) {
                    self.down(30);
                }
            }
            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method),
        }
    }

    fn device(&self, state: u32, why: u32) {
        let old = bus::get::<u32>(&self.tree.borrow()[WIFI][DEVICE], "State").unwrap_or(0);
        self.set(WIFI, DEVICE, vec![("State", state.to_variant())]);
        self.emit(WIFI, DEVICE, "StateChanged", (state, old, why).to_variant());
    }

    fn down(&self, state: u32) {
        if self.tree.borrow().contains_key(ACTIVE_PATH) {
            self.remove(ACTIVE_PATH, ACTIVE);
            self.set(WIFI, DEVICE, vec![("ActiveConnection", p("/").to_variant()), ("Ip4Config", p("/").to_variant())]);
            self.set(WIFI, WIRELESS, vec![("ActiveAccessPoint", p("/").to_variant())]);
        }
        self.device(state, 0);
    }

    fn activate(self: &Rc<Self>, connection: String, ap: String) {
        let me = self.clone();
        glib::spawn_future_local(async move {
            let wait = |ms| glib::timeout_future(Duration::from_millis(ms));
            let name: String = bus::get(&me.saved.borrow()[&connection]["connection"], "id").unwrap_or_default();
            me.add(ACTIVE_PATH, ACTIVE, props(vec![
                ("Id", name.to_variant()),
                ("Connection", p(&connection).to_variant()),
            ]));
            me.set(WIFI, DEVICE, vec![("ActiveConnection", p(ACTIVE_PATH).to_variant())]);
            me.set(WIFI, WIRELESS, vec![("ActiveAccessPoint", p(&ap).to_variant())]);
            me.device(40, 0);
            me.device(50, 0);
            wait(250).await;
            let mut again = false;
            loop {
                let Some(s) = me.saved.borrow().get(&connection).cloned() else { return };
                let ssid = ssid_of(&s).expect("ssid");
                if me.silent.borrow().contains(&ssid) {
                    me.device(120, 11);
                    return me.down(30);
                }
                let right = me.passwords.borrow().get(&ssid).cloned();
                let given = s.get("802-11-wireless-security").and_then(|x| bus::get::<String>(x, "psk"));
                if right.is_none() || right == given {
                    break;
                }
                again |= given.is_some();
                me.device(60, 0);
                let Some(psk) = me.ask(&connection, &s, again).await else {
                    me.device(120, 7);
                    return me.down(30);
                };
                if let Some(s) = me.saved.borrow_mut().get_mut(&connection) {
                    s.entry("802-11-wireless-security".into()).or_default().insert("psk".into(), psk.to_variant());
                }
                me.device(50, 0);
                wait(250).await;
            }
            me.device(70, 0);
            wait(200).await;
            if !me.saved.borrow().contains_key(&connection) {
                return;
            }
            me.ip(WIFI_IP, "192.168.1.77");
            me.set(WIFI, WIRELESS, vec![("Bitrate", 866_000u32.to_variant())]);
            me.set(WIFI, DEVICE, vec![("Ip4Config", p(WIFI_IP).to_variant())]);
            me.device(100, 0);
        });
    }

    async fn ask(&self, connection: &str, s: &Settings, again: bool) -> Option<String> {
        let agent = self.agent.borrow().clone()?;
        let mut s = s.clone();
        s.get_mut("802-11-wireless-security")?.remove("psk");
        let flags = 1u32 | 4 | if again { 2 } else { 0 };
        let args = (s, p(connection), "802-11-wireless-security", Vec::<String>::new(), flags).to_variant();
        let r = self
            .conn
            .call_future(
                Some(&agent),
                "/org/freedesktop/NetworkManager/SecretAgent",
                AGENT,
                "GetSecrets",
                Some(&args),
                None,
                gio::DBusCallFlags::NONE,
                60_000,
            )
            .await
            .ok()?;
        bus::get(&bus::interfaces(&r.child_value(0))["802-11-wireless-security"], "psk")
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
