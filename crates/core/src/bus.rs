//! Services on the system bus that describe themselves with an ObjectManager
//! (NetworkManager, BlueZ): a local copy of their objects, kept up to date.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk::glib::variant::{ObjectPath, ToVariant};
use gtk::{gio, glib};

pub type Props = HashMap<String, glib::Variant>;
/// Object path → interface → properties.
pub type Tree = HashMap<String, HashMap<String, Props>>;

const MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Changes come in bursts (a scan touches every access point).
const SETTLE: Duration = Duration::from_millis(60);

/// The system bus, or the private one tests put in DBUS_SYSTEM_BUS_ADDRESS.
pub fn system() -> Result<gio::DBusConnection, glib::Error> {
    gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE)
}

pub fn path(p: &str) -> ObjectPath {
    ObjectPath::try_from(p).unwrap_or_else(|_| ObjectPath::try_from("/").expect("root path"))
}

/// What went wrong, without D-Bus's prefix.
pub fn message(e: &glib::Error) -> String {
    let mut e = e.clone();
    gio::DBusError::strip_remote_error(&mut e);
    e.message().trim_end_matches('.').to_owned()
}

pub fn get<T: glib::variant::FromVariant>(p: &Props, key: &str) -> Option<T> {
    p.get(key)?.get::<T>()
}

/// An object path property; "/" means none.
pub fn object(p: &Props, key: &str) -> Option<String> {
    let s = p.get(key)?.str()?.to_owned();
    (s != "/").then_some(s)
}

pub fn objects(p: &Props, key: &str) -> Vec<String> {
    p.get(key).map(|v| v.iter().filter_map(|x| x.str().map(str::to_owned)).collect()).unwrap_or_default()
}

/// `a{sv}`
pub fn dict(v: &glib::Variant) -> Props {
    v.iter()
        .filter_map(|e| Some((e.child_value(0).str()?.to_owned(), e.child_value(1).as_variant()?)))
        .collect()
}

/// `a{sa{sv}}`
pub fn interfaces(v: &glib::Variant) -> HashMap<String, Props> {
    v.iter().filter_map(|e| Some((e.child_value(0).str()?.to_owned(), dict(&e.child_value(1))))).collect()
}

pub fn tree(v: &glib::Variant) -> Tree {
    v.iter().filter_map(|e| Some((e.child_value(0).str()?.to_owned(), interfaces(&e.child_value(1))))).collect()
}

pub struct Signal<'a> {
    pub path: &'a str,
    pub interface: &'a str,
    pub member: &'a str,
    pub args: &'a glib::Variant,
}

/// Path, interface, member, arguments.
type Change = (String, String, String, glib::Variant);

type OnSignal = Box<dyn Fn(&Signal)>;

pub struct Objects {
    pub conn: gio::DBusConnection,
    name: &'static str,
    root: &'static str,
    tree: RefCell<Tree>,
    /// Changes heard while everything is being read; they're applied on top of it.
    heard: RefCell<Option<Vec<Change>>>,
    /// The service's unique name while it runs.
    owner: RefCell<Option<String>>,
    pending: Cell<bool>,
    on_change: Box<dyn Fn()>,
    on_signal: OnSignal,
    sub: RefCell<Option<gio::SignalSubscription>>,
    watch: RefCell<Option<gio::WatcherId>>,
}

impl Objects {
    /// `on_change` runs (a moment) after objects changed, or the service came or
    /// went; `on_signal` at once, for every other signal.
    pub fn start(
        conn: &gio::DBusConnection,
        name: &'static str,
        root: &'static str,
        on_change: impl Fn() + 'static,
        on_signal: impl Fn(&Signal) + 'static,
    ) -> Rc<Self> {
        let o = Rc::new(Objects {
            conn: conn.clone(),
            name,
            root,
            tree: RefCell::default(),
            heard: RefCell::default(),
            owner: RefCell::default(),
            pending: Cell::new(false),
            on_change: Box::new(on_change),
            on_signal: Box::new(on_signal),
            sub: RefCell::default(),
            watch: RefCell::default(),
        });
        let weak = Rc::downgrade(&o);
        let sub = conn.subscribe_to_signal(Some(name), None, None, None, None, gio::DBusSignalFlags::NONE, move |s| {
            if let Some(o) = weak.upgrade() {
                o.signal(&Signal {
                    path: s.object_path,
                    interface: s.interface_name,
                    member: s.signal_name,
                    args: s.parameters,
                });
            }
        });
        *o.sub.borrow_mut() = Some(sub);
        let (w1, w2) = (Rc::downgrade(&o), Rc::downgrade(&o));
        let watch = gio::bus_watch_name_on_connection(
            conn,
            name,
            gio::BusNameWatcherFlags::NONE,
            move |_, _, owner| {
                if let Some(o) = w1.upgrade() {
                    *o.owner.borrow_mut() = Some(owner.to_owned());
                    o.load();
                }
            },
            move |_, _| {
                if let Some(o) = w2.upgrade() {
                    *o.owner.borrow_mut() = None;
                    o.tree.borrow_mut().clear();
                    o.changed();
                }
            },
        );
        *o.watch.borrow_mut() = Some(watch);
        o
    }

    pub fn running(&self) -> bool {
        self.owner.borrow().is_some()
    }

    pub fn owner(&self) -> Option<String> {
        self.owner.borrow().clone()
    }

    pub fn tree(&self) -> std::cell::Ref<'_, Tree> {
        self.tree.borrow()
    }

    /// Read everything anew. The answer may be handled a moment after signals that
    /// were sent later, so those are kept and applied once it's there.
    fn load(self: &Rc<Self>) {
        *self.heard.borrow_mut() = Some(Vec::new());
        let weak = Rc::downgrade(self);
        self.conn.call(
            Some(self.name),
            self.root,
            MANAGER,
            "GetManagedObjects",
            None,
            None,
            gio::DBusCallFlags::NONE,
            10_000,
            gio::Cancellable::NONE,
            move |r| {
                let Some(o) = weak.upgrade() else { return };
                let heard = o.heard.take().unwrap_or_default();
                match r {
                    Ok(v) => {
                        *o.tree.borrow_mut() = tree(&v.child_value(0));
                        // Older ones are in the answer already; in order they end up the same.
                        for (path, interface, member, args) in &heard {
                            o.apply(&Signal { path, interface, member, args });
                        }
                        o.changed();
                    }
                    Err(e) => eprintln!("papershell: {}: {}", o.name, message(&e)),
                }
            },
        );
    }

    fn signal(self: &Rc<Self>, s: &Signal) {
        if matches!(s.interface, MANAGER | PROPERTIES) {
            if let Some(h) = self.heard.borrow_mut().as_mut() {
                h.push((s.path.to_owned(), s.interface.to_owned(), s.member.to_owned(), s.args.clone()));
            }
        }
        self.apply(s);
    }

    fn apply(self: &Rc<Self>, s: &Signal) {
        match (s.interface, s.member) {
            (MANAGER, "InterfacesAdded") => {
                let Some(p) = s.args.child_value(0).str().map(str::to_owned) else { return };
                self.tree.borrow_mut().entry(p).or_default().extend(interfaces(&s.args.child_value(1)));
                self.changed();
            }
            (MANAGER, "InterfacesRemoved") => {
                let Some(p) = s.args.child_value(0).str().map(str::to_owned) else { return };
                let mut t = self.tree.borrow_mut();
                if let Some(o) = t.get_mut(&p) {
                    for i in s.args.child_value(1).iter() {
                        o.remove(i.str().unwrap_or_default());
                    }
                    if o.is_empty() {
                        t.remove(&p);
                    }
                }
                drop(t);
                self.changed();
            }
            (PROPERTIES, "PropertiesChanged") => {
                let Some(i) = s.args.child_value(0).str().map(str::to_owned) else { return };
                let mut t = self.tree.borrow_mut();
                // Only objects we know: the rest of a new one arrives with it.
                let Some(props) = t.get_mut(s.path).and_then(|o| o.get_mut(&i)) else { return };
                props.extend(dict(&s.args.child_value(1)));
                for gone in s.args.child_value(2).iter() {
                    props.remove(gone.str().unwrap_or_default());
                }
                drop(t);
                self.changed();
            }
            _ => (self.on_signal)(s),
        }
    }

    /// Tell the owner, once things have settled.
    pub fn changed(self: &Rc<Self>) {
        if self.pending.replace(true) {
            return;
        }
        let weak: Weak<Self> = Rc::downgrade(self);
        glib::timeout_add_local_once(SETTLE, move || {
            if let Some(o) = weak.upgrade() {
                o.pending.set(false);
                (o.on_change)();
            }
        });
    }

    pub async fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<glib::Variant>,
    ) -> Result<glib::Variant, glib::Error> {
        self.call_for(path, interface, method, args, 60_000).await
    }

    /// With a limit in milliseconds.
    pub async fn call_for(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<glib::Variant>,
        limit: i32,
    ) -> Result<glib::Variant, glib::Error> {
        self.conn
            .call_future(Some(self.name), path, interface, method, args.as_ref(), None, gio::DBusCallFlags::NONE, limit)
            .await
    }

    pub async fn set(&self, path: &str, interface: &str, property: &str, value: &glib::Variant) -> Result<(), glib::Error> {
        // Into a variant (`v`), whatever it is.
        let args = glib::Variant::tuple_from_iter([
            interface.to_variant(),
            property.to_variant(),
            glib::Variant::from_variant(value),
        ]);
        self.call(path, PROPERTIES, "Set", Some(args)).await.map(drop)
    }
}

impl Drop for Objects {
    fn drop(&mut self) {
        if let Some(w) = self.watch.borrow_mut().take() {
            gio::bus_unwatch_name(w);
        }
    }
}
