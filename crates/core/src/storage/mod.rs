//! Drives and what's on them, through udisks.
//!
//! [`Storage`] keeps a [`State`] that listeners hear about, and does what people
//! ask for. It never writes to a drive itself.

pub mod model;
pub mod startup;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk::{gio, glib, prelude::*};

use crate::bus::{self, Objects, Props};
use model::*;

pub use model::{Busy, Drive, DriveKind, Health, Mount, State, System, Volume};

/// Someone may have to type a password first.
const PATIENCE: i32 = 150_000;

type Listener = Box<dyn Fn(&State)>;

pub struct Storage {
    objects: Rc<Objects>,
    busy: RefCell<HashMap<String, Busy>>,
    worn: RefCell<HashMap<String, u8>>,
    failed: RefCell<Option<(String, String)>>,
    /// Where to look for read-only mounts.
    mountinfo: std::path::PathBuf,
    loops: bool,
    state: RefCell<State>,
    listeners: RefCell<Vec<Rc<Listener>>>,
}

impl Storage {
    pub fn start(conn: &gio::DBusConnection) -> Rc<Self> {
        // (Tests have their own.)
        let mounts = std::env::var("PAPERSHELL_MOUNTINFO").unwrap_or_else(|_| "/proc/self/mountinfo".into());
        Self::start_with(conn, &mounts, false)
    }

    pub fn start_with(conn: &gio::DBusConnection, mountinfo: &str, loops: bool) -> Rc<Self> {
        let s = Rc::new_cyclic(|weak: &Weak<Storage>| {
            let weak = weak.clone();
            Storage {
                objects: Objects::start(
                    conn,
                    UDISKS,
                    ROOT,
                    move || {
                        if let Some(s) = weak.upgrade() {
                            s.update();
                        }
                    },
                    |_| {},
                ),
                busy: RefCell::default(),
                worn: RefCell::default(),
                failed: RefCell::default(),
                mountinfo: mountinfo.into(),
                loops,
                state: RefCell::default(),
                listeners: RefCell::default(),
            }
        });
        // It's started when somebody asks for it.
        let o = s.objects.clone();
        glib::spawn_future_local(async move {
            let _ = o.call("/org/freedesktop/UDisks2/Manager", "org.freedesktop.DBus.Peer", "Ping", None).await;
        });
        s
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
        let more = Besides {
            busy: self.busy.borrow().clone(),
            read_only: read_only_mounts(&std::fs::read_to_string(&self.mountinfo).unwrap_or_default()),
            worn: self.worn.borrow().clone(),
            loops: self.loops,
        };
        let mut st = read(&self.objects.tree(), &more, self.objects.running());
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

    pub fn clear_failure(&self) {
        if self.failed.take().is_some() {
            self.update();
        }
    }

    /// Do something with a volume, and remember how it went.
    fn work(self: &Rc<Self>, path: &str, what: Busy, method: &'static str, options: Props) {
        if self.busy.borrow().contains_key(path) {
            return;
        }
        self.busy.borrow_mut().insert(path.to_owned(), what);
        self.failed.take();
        self.update();
        let (me, path) = (self.clone(), path.to_owned());
        glib::spawn_future_local(async move {
            let args = (options,).to_variant();
            let r = me.objects.call_for(&path, FILESYSTEM, method, Some(args), PATIENCE).await;
            me.busy.borrow_mut().remove(&path);
            if let Err(e) = r {
                let name = gio::DBusError::remote_error(&e).map(|s| s.to_string()).unwrap_or_default();
                eprintln!("papershell: storage: {method}: {}", bus::message(&e));
                if let Some(why) = explain(&name, &bus::message(&e)) {
                    *me.failed.borrow_mut() = Some((path, why));
                }
            }
            me.update();
        });
    }

    pub fn mount(self: &Rc<Self>, path: &str, read_only: bool) {
        let mut options = Props::new();
        if read_only {
            options.insert("options".into(), "ro".to_variant());
        }
        self.work(path, Busy::Mounting, "Mount", options);
    }

    pub fn unmount(self: &Rc<Self>, path: &str) {
        self.work(path, Busy::Unmounting, "Unmount", Props::new());
    }

    /// Have the drives look at their health. A sleeping disk is left asleep.
    pub fn check_health(self: &Rc<Self>) {
        let all: Vec<(String, bool)> = self
            .objects
            .tree()
            .iter()
            .filter_map(|(p, o)| {
                let ata = o.get(ATA).is_some_and(|a| bus::get(a, "SmartSupported") == Some(true));
                (ata || o.contains_key(NVME)).then(|| (p.clone(), ata))
            })
            .collect();
        for (path, ata) in all {
            let me = self.clone();
            glib::spawn_future_local(async move {
                let options = if ata { Props::from([("nowakeup".to_owned(), true.to_variant())]) } else { Props::new() };
                let iface = if ata { ATA } else { NVME };
                // Asleep, or not allowed: what's known already will do.
                let _ = me.objects.call(&path, iface, "SmartUpdate", Some((options,).to_variant())).await;
                if ata {
                    return;
                }
                let r = me.objects.call(&path, NVME, "SmartGetAttributes", Some((Props::new(),).to_variant())).await;
                if let Some(n) = r.ok().and_then(|v| bus::get::<u8>(&bus::dict(&v.child_value(0)), "percent_used")) {
                    me.worn.borrow_mut().insert(path, n);
                    me.update();
                }
            });
        }
    }
}

/// How full a mounted volume is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
}

impl Space {
    /// 0 to 1.
    pub fn used(&self) -> f64 {
        if self.total == 0 { 0.0 } else { (self.total - self.free.min(self.total)) as f64 / self.total as f64 }
    }
}

/// Asks in the background: a drive that hangs doesn't hang us.
pub async fn space(mount: &str) -> Option<Space> {
    let info = gio::File::for_path(mount)
        .query_filesystem_info_future("filesystem::size,filesystem::free", glib::Priority::DEFAULT)
        .await
        .ok()?;
    let n = |k: &str| info.has_attribute(k).then(|| info.attribute_uint64(k));
    Some(Space { total: n("filesystem::size")?, free: n("filesystem::free")? })
}
