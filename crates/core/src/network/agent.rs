//! NetworkManager's way to ask for passwords: the saved one was wrong, or there is none.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib, prelude::*};

use super::Network;
use super::model::{Settings, ssid_of};
use crate::bus;

const PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";
const IFACE: &str = "org.freedesktop.NetworkManager.SecretAgent";
const WIFI: &str = "802-11-wireless-security";

const XML: &str = r#"
<node><interface name="org.freedesktop.NetworkManager.SecretAgent">
  <method name="GetSecrets">
    <arg type="a{sa{sv}}" direction="in"/><arg type="o" direction="in"/><arg type="s" direction="in"/>
    <arg type="as" direction="in"/><arg type="u" direction="in"/><arg type="a{sa{sv}}" direction="out"/>
  </method>
  <method name="CancelGetSecrets"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
  <method name="SaveSecrets"><arg type="a{sa{sv}}" direction="in"/><arg type="o" direction="in"/></method>
  <method name="DeleteSecrets"><arg type="a{sa{sv}}" direction="in"/><arg type="o" direction="in"/></method>
</interface></node>"#;

pub struct Request {
    pub ssid: Vec<u8>,
    /// The saved connection.
    pub connection: String,
    /// The password we had was wrong.
    pub again: bool,
    key: &'static str,
    invocation: RefCell<Option<gio::DBusMethodInvocation>>,
}

impl Request {
    pub fn answer(&self, password: &str) {
        let Some(inv) = self.invocation.take() else { return };
        let secrets = Settings::from([(WIFI.to_owned(), bus::Props::from([(self.key.to_owned(), password.to_variant())]))]);
        inv.return_value(Some(&(secrets,).to_variant()));
    }

    pub fn cancel(&self) {
        if let Some(inv) = self.invocation.take() {
            inv.return_dbus_error(&format!("{IFACE}.UserCanceled"), "cancelled");
        }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct Agent {
    _object: gio::RegistrationId,
    _watch: Watch,
}

struct Watch(Option<gio::WatcherId>);

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            gio::bus_unwatch_name(w);
        }
    }
}

/// `ask` shows a prompt and answers the request (dropping it cancels);
/// `gone` hides it, NetworkManager isn't interested any more.
pub fn start(
    network: &Rc<Network>,
    ask: impl Fn(Rc<Request>) + 'static,
    gone: impl Fn(&str) + 'static,
) -> Result<Agent, glib::Error> {
    let conn = network.conn();
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let iface = node.lookup_interface(IFACE).expect("interface");
    let weak = Rc::downgrade(network);
    let object = conn
        .register_object(PATH, &iface)
        .method_call(move |_, sender, _, _, method, args, inv| {
            // Only NetworkManager gets passwords.
            let from_nm = weak.upgrade().and_then(|n| n.owner()).is_some_and(|o| Some(o.as_str()) == sender);
            if !from_nm {
                return inv.return_dbus_error(&format!("{IFACE}.PermissionDenied"), "not NetworkManager");
            }
            let text = |i| args.child_value(i).str().unwrap_or_default().to_owned();
            match method {
                "GetSecrets" => {
                    let s = bus::interfaces(&args.child_value(0));
                    let flags = args.child_value(4).get::<u32>().unwrap_or(0);
                    // Only for Wi-Fi someone wants to join right now: 1 = may ask, 4 = asked for by the user.
                    let wanted = text(2) == WIFI && flags & 1 != 0 && flags & 4 != 0;
                    match ssid_of(&s).filter(|_| wanted) {
                        Some(ssid) => {
                            let wep = args.child_value(3).iter().any(|h| h.str() == Some("wep-key0"))
                                || s.get(WIFI).and_then(|w| bus::get::<String>(w, "key-mgmt")).as_deref() == Some("none");
                            ask(Rc::new(Request {
                                ssid,
                                connection: text(1),
                                again: flags & 2 != 0,
                                key: if wep { "wep-key0" } else { "psk" },
                                invocation: RefCell::new(Some(inv)),
                            }));
                        }
                        None => inv.return_dbus_error(&format!("{IFACE}.NoSecrets"), "not here"),
                    }
                }
                "CancelGetSecrets" => {
                    gone(&text(0));
                    inv.return_value(None);
                }
                // NetworkManager keeps them itself.
                _ => inv.return_value(None),
            }
        })
        .build()?;

    // Introduce ourselves, again whenever NetworkManager restarts.
    let watch = gio::bus_watch_name_on_connection(
        conn,
        super::model::NM,
        gio::BusNameWatcherFlags::NONE,
        |conn, name, _| {
            conn.call(
                Some(name),
                "/org/freedesktop/NetworkManager/AgentManager",
                "org.freedesktop.NetworkManager.AgentManager",
                "Register",
                Some(&("papershell",).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                10_000,
                gio::Cancellable::NONE,
                |r| {
                    if let Err(e) = r {
                        eprintln!("papershell: network passwords: {}", bus::message(&e));
                    }
                },
            );
        },
        |_, _| {},
    );
    Ok(Agent { _object: object, _watch: Watch(Some(watch)) })
}
