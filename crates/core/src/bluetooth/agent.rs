//! BlueZ's questions while pairing.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::{gio, glib, prelude::*};

use super::Bluetooth;
use crate::bus;

const PATH: &str = "/dev/papershell/BluetoothAgent";
const IFACE: &str = "org.bluez.Agent1";
const MANAGER: &str = "org.bluez.AgentManager1";

const XML: &str = r#"
<node><interface name="org.bluez.Agent1">
  <method name="Release"/>
  <method name="RequestPinCode"><arg type="o" direction="in"/><arg type="s" direction="out"/></method>
  <method name="DisplayPinCode"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
  <method name="RequestPasskey"><arg type="o" direction="in"/><arg type="u" direction="out"/></method>
  <method name="DisplayPasskey"><arg type="o" direction="in"/><arg type="u" direction="in"/><arg type="q" direction="in"/></method>
  <method name="RequestConfirmation"><arg type="o" direction="in"/><arg type="u" direction="in"/></method>
  <method name="RequestAuthorization"><arg type="o" direction="in"/></method>
  <method name="AuthorizeService"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
  <method name="Cancel"/>
</interface></node>"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Does the device show this code?
    Confirm(String),
    /// Which code does the device want? Letters and digits.
    Pin,
    /// … digits only.
    Passkey,
    /// Type this on the device; so many are typed already.
    Show { code: String, typed: usize },
    /// May it pair?
    Pair,
    /// May it connect? (Paired, but not trusted.)
    Connect,
}

pub struct Question {
    /// The device's object.
    pub device: String,
    pub ask: Ask,
    invocation: RefCell<Option<gio::DBusMethodInvocation>>,
}

impl Question {
    /// Yes, or the code asked for.
    pub fn answer(&self, code: &str) {
        let Some(inv) = self.invocation.take() else { return };
        match self.ask {
            Ask::Pin => inv.return_value(Some(&(code,).to_variant())),
            Ask::Passkey => match code.parse::<u32>() {
                Ok(n) => inv.return_value(Some(&(n,).to_variant())),
                Err(_) => inv.return_dbus_error("org.bluez.Error.Rejected", "not a number"),
            },
            _ => inv.return_value(None),
        }
    }

    pub fn refuse(&self) {
        if let Some(inv) = self.invocation.take() {
            inv.return_dbus_error("org.bluez.Error.Canceled", "no");
        }
    }

    /// What's wrong with a typed code.
    pub fn complain(&self, code: &str) -> Option<&'static str> {
        let ok = match self.ask {
            Ask::Pin => (1..=16).contains(&code.len()),
            Ask::Passkey => (1..=6).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_digit()),
            _ => true,
        };
        (!ok).then_some(if self.ask == Ask::Pin { "The code has 1 to 16 characters." } else { "The code is a number of up to 6 digits." })
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        self.refuse();
    }
}

pub struct Agent {
    _object: gio::RegistrationId,
    watch: Option<gio::WatcherId>,
}

impl Drop for Agent {
    fn drop(&mut self) {
        if let Some(w) = self.watch.take() {
            gio::bus_unwatch_name(w);
        }
    }
}

/// `ask` shows a question and answers it (dropping it refuses); for
/// [`Ask::Show`] there's nothing to answer. `gone` takes it away.
pub fn start(
    bluetooth: &Rc<Bluetooth>,
    ask: impl Fn(Rc<Question>) + 'static,
    gone: impl Fn() + 'static,
) -> Result<Agent, glib::Error> {
    let conn = bluetooth.conn();
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let iface = node.lookup_interface(IFACE).expect("interface");
    let weak = Rc::downgrade(bluetooth);
    let object = conn
        .register_object(PATH, &iface)
        .method_call(move |_, sender, _, _, method, args, inv| {
            // Only BlueZ may ask.
            let from_bluez = weak.upgrade().and_then(|b| b.owner()).is_some_and(|o| Some(o.as_str()) == sender);
            if !from_bluez {
                return inv.return_dbus_error("org.bluez.Error.Rejected", "not BlueZ");
            }
            let number = |i| format!("{:06}", args.child_value(i).get::<u32>().unwrap_or(0));
            let question = match method {
                "RequestConfirmation" => Ask::Confirm(number(1)),
                "RequestPinCode" => Ask::Pin,
                "RequestPasskey" => Ask::Passkey,
                "RequestAuthorization" => Ask::Pair,
                "AuthorizeService" => Ask::Connect,
                "DisplayPasskey" => {
                    Ask::Show { code: number(1), typed: args.child_value(2).get::<u16>().unwrap_or(0) as usize }
                }
                "DisplayPinCode" => {
                    Ask::Show { code: args.child_value(1).str().unwrap_or_default().to_owned(), typed: 0 }
                }
                _ => {
                    // Cancel, Release
                    gone();
                    return inv.return_value(None);
                }
            };
            let device = args.child_value(0).str().unwrap_or_default().to_owned();
            let invocation = RefCell::new(Some(inv));
            if matches!(question, Ask::Show { .. }) {
                // Only to be shown.
                if let Some(inv) = invocation.take() {
                    inv.return_value(None);
                }
            }
            ask(Rc::new(Question { device, ask: question, invocation }));
        })
        .build()?;

    // Introduce ourselves whenever BlueZ starts.
    let watch = gio::bus_watch_name_on_connection(
        conn,
        super::model::BLUEZ,
        gio::BusNameWatcherFlags::NONE,
        |conn, name, _| {
            let call = |method: &str, args: glib::Variant| {
                conn.call(
                    Some(name),
                    "/org/bluez",
                    MANAGER,
                    method,
                    Some(&args),
                    None,
                    gio::DBusCallFlags::NONE,
                    10_000,
                    gio::Cancellable::NONE,
                    |r| {
                        if let Err(e) = r {
                            eprintln!("papershell: bluetooth pairing: {}", bus::message(&e));
                        }
                    },
                );
            };
            call("RegisterAgent", (bus::path(PATH), "KeyboardDisplay").to_variant());
            call("RequestDefaultAgent", (bus::path(PATH),).to_variant());
        },
        |_, _| {},
    );
    Ok(Agent { _object: object, watch: Some(watch) })
}
