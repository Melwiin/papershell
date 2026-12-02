//! A stand-in for BlueZ on a private bus: one adapter and a few devices.

#[path = "service.rs"]
mod service;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib, prelude::*};
use papershell_core::bluetooth::model::*;
pub use service::{Bus, until};
use service::{Service, p, props};

pub const HCI: &str = "/org/bluez/hci0";

const XML: &str = r#"<node>
<interface name="org.freedesktop.DBus.ObjectManager">
  <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
</interface>
<interface name="org.bluez.Adapter1">
  <property name="Powered" type="b" access="readwrite"/>
  <property name="Alias" type="s" access="readwrite"/>
  <property name="Discoverable" type="b" access="readwrite"/>
  <method name="StartDiscovery"/><method name="StopDiscovery"/>
  <method name="RemoveDevice"><arg type="o" direction="in"/></method>
</interface>
<interface name="org.bluez.Device1">
  <property name="Trusted" type="b" access="readwrite"/>
  <property name="Alias" type="s" access="readwrite"/>
  <method name="Connect"/><method name="Disconnect"/><method name="Pair"/><method name="CancelPairing"/>
</interface>
<interface name="org.bluez.AgentManager1">
  <method name="RegisterAgent"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
  <method name="RequestDefaultAgent"><arg type="o" direction="in"/></method>
</interface>
</node>"#;

/// How a device behaves.
#[derive(Clone, Debug, PartialEq)]
pub enum Manner {
    /// Pairs and connects.
    Easy,
    /// Shows 123456 and wants to know whether we see the same.
    Compare,
    /// Wants a code typed here.
    Code(&'static str),
    /// Wants 004242 typed there.
    Keyboard,
    /// Not there.
    Away,
    /// Never finishes pairing.
    Endless,
}

pub struct FakeBluez {
    service: Service,
    manners: RefCell<HashMap<String, Manner>>,
    /// The name and object of the agent.
    pub agent: RefCell<Option<(String, String)>>,
    waiting: RefCell<HashMap<String, gio::DBusMethodInvocation>>,
}

impl std::ops::Deref for FakeBluez {
    type Target = Service;
    fn deref(&self) -> &Service {
        &self.service
    }
}

impl FakeBluez {
    pub fn start(conn: &gio::DBusConnection, powered: bool) -> Rc<Self> {
        let f = Rc::new(FakeBluez {
            service: Service::new(conn, "/"),
            manners: RefCell::default(),
            agent: RefCell::default(),
            waiting: RefCell::default(),
        });
        f.put(HCI, ADAPTER, props(vec![
            ("Alias", "desk".to_variant()),
            ("Powered", powered.to_variant()),
            ("Discovering", false.to_variant()),
            ("Discoverable", false.to_variant()),
        ]));
        f.export("/", "org.freedesktop.DBus.ObjectManager");
        f.export("/org/bluez", "org.bluez.AgentManager1");
        f.export(HCI, ADAPTER);
        f.own(BLUEZ);
        f
    }

    /// `signal`: in range, waiting to be found.
    pub fn device(self: &Rc<Self>, n: u32, name: &str, icon: &str, paired: bool, signal: Option<i16>, manner: Manner) -> String {
        let path = format!("{HCI}/dev_{n:02}");
        let mut d = props(vec![
            ("Alias", if name.is_empty() { format!("00-00-00-00-00-{n:02}") } else { name.to_owned() }.to_variant()),
            ("Address", format!("00:00:00:00:00:{n:02}").to_variant()),
            ("Icon", icon.to_variant()),
            ("Paired", paired.to_variant()),
            ("Trusted", paired.to_variant()),
            ("Connected", false.to_variant()),
        ]);
        if !name.is_empty() {
            d.insert("Name".into(), name.to_variant());
        }
        if let Some(s) = signal {
            d.insert("RSSI".into(), s.to_variant());
        }
        self.manners.borrow_mut().insert(path.clone(), manner);
        self.export(&path, DEVICE);
        self.add(&path, DEVICE, d);
        path
    }

    pub fn manner(&self, path: &str, m: Manner) {
        self.manners.borrow_mut().insert(path.into(), m);
    }

    pub fn battery(&self, path: &str, percent: u8) {
        self.add(path, BATTERY, props(vec![("Percentage", percent.to_variant())]));
    }

    fn export(self: &Rc<Self>, path: &str, iface: &str) {
        let node = gio::DBusNodeInfo::for_xml(XML).expect("xml");
        let info = node.lookup_interface(iface).expect(iface);
        let (w1, w2, w3) = (Rc::downgrade(self), Rc::downgrade(self), Rc::downgrade(self));
        let id = self
            .conn
            .register_object(path, &info)
            .method_call(move |_, sender, path, _, method, args, inv| {
                if let Some(f) = w1.upgrade() {
                    f.call(sender.unwrap_or_default(), path, method, &args, inv);
                }
            })
            .property(move |_, _, path, iface, name| w2.upgrade().expect("fake").tree.borrow()[path][iface][name].clone())
            .set_property(move |_, _, path, iface, name, v| {
                if let Some(f) = w3.upgrade() {
                    f.set(path, iface, vec![(name, v)]);
                }
                true
            })
            .build()
            .expect("export");
        self.keep(path, id);
    }

    fn call(self: &Rc<Self>, sender: &str, path: &str, method: &str, args: &glib::Variant, inv: gio::DBusMethodInvocation) {
        let me = self.clone();
        let path = path.to_owned();
        let failed = |inv: gio::DBusMethodInvocation, name: &str, text: &str| {
            inv.return_dbus_error(&format!("org.bluez.Error.{name}"), text);
        };
        match method {
            "GetManagedObjects" => inv.return_value(Some(&self.managed())),
            "RegisterAgent" => {
                let at = args.child_value(0).str().unwrap_or_default().to_owned();
                *self.agent.borrow_mut() = Some((sender.to_owned(), at));
                inv.return_value(None);
            }
            "RequestDefaultAgent" => inv.return_value(None),
            "StartDiscovery" | "StopDiscovery" => {
                inv.return_value(None);
                self.set(HCI, ADAPTER, vec![("Discovering", (method == "StartDiscovery").to_variant())]);
            }
            "RemoveDevice" => {
                inv.return_value(None);
                let gone = args.child_value(0).str().unwrap_or_default().to_owned();
                self.unexport(&gone);
                self.remove(&gone);
            }
            "Connect" => {
                glib::spawn_future_local(async move {
                    glib::timeout_future(Duration::from_millis(250)).await;
                    if me.manners.borrow().get(&path) == Some(&Manner::Away) {
                        return failed(inv, "Failed", "br-connection-page-timeout");
                    }
                    me.set(&path, DEVICE, vec![("Connected", true.to_variant())]);
                    inv.return_value(None);
                });
            }
            "Disconnect" => {
                self.set(&path, DEVICE, vec![("Connected", false.to_variant())]);
                inv.return_value(None);
            }
            "CancelPairing" => {
                inv.return_value(None);
                if let Some(w) = self.waiting.borrow_mut().remove(&path) {
                    failed(w, "AuthenticationCanceled", "Authentication Canceled");
                }
            }
            "Pair" => {
                let manner = self.manners.borrow()[&path].clone();
                self.waiting.borrow_mut().insert(path.clone(), inv);
                glib::spawn_future_local(async move {
                    glib::timeout_future(Duration::from_millis(150)).await;
                    let o = p(&path);
                    let ok = match manner {
                        Manner::Endless => return,
                        Manner::Easy => true,
                        Manner::Away => false,
                        Manner::Compare => me.ask("RequestConfirmation", (o, 123_456u32).to_variant()).await.is_ok(),
                        Manner::Code(right) => {
                            let r = me.ask("RequestPinCode", (o,).to_variant()).await;
                            r.is_ok_and(|v| v.child_value(0).str() == Some(right))
                        }
                        Manner::Keyboard => {
                            let mut ok = true;
                            for typed in 0..=6u16 {
                                ok &= me.ask("DisplayPasskey", (o.clone(), 4242u32, typed).to_variant()).await.is_ok();
                                glib::timeout_future(Duration::from_millis(120)).await;
                            }
                            let _ = me.ask("Cancel", ().to_variant()).await;
                            ok
                        }
                    };
                    let Some(inv) = me.waiting.borrow_mut().remove(&path) else { return };
                    if !ok {
                        return failed(inv, "AuthenticationFailed", "Authentication Failed");
                    }
                    me.set(&path, DEVICE, vec![("Paired", true.to_variant())]);
                    inv.return_value(None);
                });
            }
            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method),
        }
    }

    /// Ask the agent.
    pub async fn ask(&self, method: &str, args: glib::Variant) -> Result<glib::Variant, glib::Error> {
        let (name, at) = self.agent.borrow().clone().expect("agent");
        self.conn
            .call_future(Some(&name), &at, "org.bluez.Agent1", method, Some(&args), None, gio::DBusCallFlags::NONE, 20_000)
            .await
    }
}
