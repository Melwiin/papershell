//! A stand-in for udisks on a private bus, with made-up drives.

#[path = "service.rs"]
mod service;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib, prelude::*};
use papershell_core::bus::{self, Props};
use papershell_core::storage::model::*;
pub use service::{Bus, until};
use service::{Service, p, props};

const XML: &str = r#"<node>
<interface name="org.freedesktop.DBus.ObjectManager">
  <method name="GetManagedObjects"><arg type="a{oa{sa{sv}}}" direction="out"/></method>
</interface>
<interface name="org.freedesktop.UDisks2.Filesystem">
  <method name="Mount"><arg type="a{sv}" direction="in"/><arg type="s" direction="out"/></method>
  <method name="Unmount"><arg type="a{sv}" direction="in"/></method>
</interface>
<interface name="org.freedesktop.UDisks2.Drive.Ata">
  <method name="SmartUpdate"><arg type="a{sv}" direction="in"/></method>
</interface>
<interface name="org.freedesktop.UDisks2.NVMe.Controller">
  <method name="SmartUpdate"><arg type="a{sv}" direction="in"/></method>
  <method name="SmartGetAttributes"><arg type="a{sv}" direction="in"/><arg type="a{sv}" direction="out"/></method>
</interface>
</node>"#;

pub const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub const MSR: &str = "E3C9E316-0B5C-4DB8-817D-F92DF00215AE";

pub struct FakeUdisks {
    service: Service,
    /// Mounting fails like this: error name and text.
    broken: RefCell<HashMap<String, (String, String)>>,
    /// Mounted with these options: path and options.
    pub mounted: RefCell<Vec<(String, String)>>,
    /// Who they were mounted for.
    pub users: RefCell<Vec<String>>,
    /// Can't even be read; don't answer.
    dead: RefCell<Vec<String>>,
    hanging: RefCell<Vec<String>>,
    /// Where files stand in for drives.
    pub dir: std::path::PathBuf,
    pub checks: RefCell<Vec<(String, bool)>>,
}

impl std::ops::Deref for FakeUdisks {
    type Target = Service;
    fn deref(&self) -> &Service {
        &self.service
    }
}

pub struct Part<'a> {
    pub fs: &'a str,
    pub label: &'a str,
    pub size: u64,
    pub kind: &'a str,
    pub mounts: &'a [&'a str],
    pub fstab: bool,
}

impl Default for Part<'_> {
    fn default() -> Self {
        Part { fs: "ntfs", label: "", size: 1_000_000_000_000, kind: "", mounts: &[], fstab: false }
    }
}

fn zero(s: &str) -> glib::Variant {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    b.to_variant()
}

fn points(all: &[&str]) -> glib::Variant {
    let v: Vec<Vec<u8>> = all.iter().map(|s| s.bytes().chain([0]).collect()).collect();
    v.to_variant()
}

impl FakeUdisks {
    pub fn start(conn: &gio::DBusConnection, dir: &std::path::Path) -> Rc<Self> {
        let f = Rc::new(FakeUdisks {
            service: Service::new(conn, ROOT),
            broken: RefCell::default(),
            mounted: RefCell::default(),
            users: RefCell::default(),
            dead: RefCell::default(),
            hanging: RefCell::default(),
            dir: dir.to_owned(),
            checks: RefCell::default(),
        });
        std::fs::create_dir_all(dir).expect("dir");
        std::fs::write(f.mountinfo(), "").expect("mountinfo");
        f.export(ROOT, "org.freedesktop.DBus.ObjectManager");
        f.own(UDISKS);
        f
    }

    /// Stands in for /proc/self/mountinfo.
    pub fn mountinfo(&self) -> String {
        self.dir.join("mountinfo").to_string_lossy().into_owned()
    }

    /// `rotation`: 0 for an SSD.
    pub fn drive(self: &Rc<Self>, id: &str, model: &str, size: u64, rotation: i32, bus: &str) -> String {
        let path = format!("{ROOT}/drives/{id}");
        self.add(&path, DRIVE, props(vec![
            ("Vendor", "".to_variant()),
            ("Model", model.to_variant()),
            ("Size", size.to_variant()),
            ("RotationRate", rotation.to_variant()),
            ("ConnectionBus", bus.to_variant()),
            ("Removable", (bus == "usb").to_variant()),
            ("CanPowerOff", (bus == "usb").to_variant()),
        ]));
        path
    }

    pub fn ata(self: &Rc<Self>, drive: &str, failing: bool) {
        self.export(drive, ATA);
        self.add(drive, ATA, props(vec![
            ("SmartSupported", true.to_variant()),
            ("SmartUpdated", 0u64.to_variant()),
            ("SmartFailing", failing.to_variant()),
            ("SmartTemperature", 307.15f64.to_variant()),
            ("SmartPowerOnSeconds", 36_000_000u64.to_variant()),
            ("SmartNumBadSectors", if failing { 12i64 } else { 0 }.to_variant()),
            ("SmartNumAttributesFailing", 0i32.to_variant()),
        ]));
    }

    pub fn nvme(self: &Rc<Self>, drive: &str) {
        self.export(drive, NVME);
        self.add(drive, NVME, props(vec![
            ("SmartUpdated", 0u64.to_variant()),
            ("SmartCriticalWarning", Vec::<String>::new().to_variant()),
            ("SmartTemperature", 313u16.to_variant()),
            ("SmartPowerOnHours", 4200u64.to_variant()),
        ]));
    }

    pub fn part(self: &Rc<Self>, drive: &str, name: &str, number: u32, x: Part) -> String {
        let path = format!("{ROOT}/block_devices/{name}");
        let mut config: Vec<(String, Props)> = Vec::new();
        if x.fstab {
            config.push(("fstab".into(), Props::new()));
        }
        self.put(&path, BLOCK, props(vec![
            ("Device", zero(&format!("/dev/{name}"))),
            ("PreferredDevice", zero(&format!("/dev/{name}"))),
            ("Drive", p(drive).to_variant()),
            ("Size", x.size.to_variant()),
            ("IdType", x.fs.to_variant()),
            ("IdVersion", if x.fs == "vfat" { "FAT32" } else { "" }.to_variant()),
            ("IdLabel", x.label.to_variant()),
            ("IdUUID", format!("uuid-{name}").to_variant()),
            ("ReadOnly", false.to_variant()),
            ("HintIgnore", false.to_variant()),
            ("Configuration", config.to_variant()),
        ]));
        self.put(&path, PARTITION, props(vec![("Number", number.to_variant()), ("Type", x.kind.to_variant())]));
        if !x.fs.is_empty() && x.fs != "swap" {
            self.put(&path, FILESYSTEM, props(vec![("MountPoints", points(x.mounts))]));
            self.export(&path, FILESYSTEM);
        }
        let all = self.tree.borrow()[&path].clone();
        self.emit(ROOT, "org.freedesktop.DBus.ObjectManager", "InterfacesAdded", (p(&path), all).to_variant());
        path
    }

    /// The disk around the partitions.
    pub fn whole(self: &Rc<Self>, drive: &str, name: &str, size: u64) {
        let path = format!("{ROOT}/block_devices/{name}");
        self.put(&path, BLOCK, props(vec![
            ("Device", zero(&format!("/dev/{name}"))),
            ("Drive", p(drive).to_variant()),
            ("Size", size.to_variant()),
        ]));
        self.add(&path, TABLE, Props::new());
    }

    pub fn broken(&self, path: &str, name: &str, text: &str) {
        let name = format!("org.freedesktop.UDisks2.Error.{name}");
        self.broken.borrow_mut().insert(path.into(), (name, text.into()));
    }

    pub fn fixed(&self, path: &str) {
        self.broken.borrow_mut().remove(path);
    }

    pub fn dead(&self, path: &str) {
        self.dead.borrow_mut().push(path.into());
    }

    pub fn hang(&self, path: &str) {
        self.hanging.borrow_mut().push(path.into());
    }

    pub fn unhang(&self, path: &str) {
        self.hanging.borrow_mut().retain(|p| p != path);
        self.dead.borrow_mut().retain(|p| p != path);
    }

    pub fn unmount_quietly(&self, path: &str) {
        std::fs::write(self.mountinfo(), "").expect("mountinfo");
        self.set(path, FILESYSTEM, vec![("MountPoints", points(&[]))]);
    }

    fn export(self: &Rc<Self>, path: &str, iface: &str) {
        let node = gio::DBusNodeInfo::for_xml(XML).expect("xml");
        let info = node.lookup_interface(iface).expect(iface);
        let weak = Rc::downgrade(self);
        let id = self
            .conn
            .register_object(path, &info)
            .method_call(move |_, _, path, _, method, args, inv| {
                if let Some(f) = weak.upgrade() {
                    f.call(path, method, &args, inv);
                }
            })
            .build()
            .expect("export");
        self.keep(path, id);
    }

    fn call(self: &Rc<Self>, path: &str, method: &str, args: &glib::Variant, inv: gio::DBusMethodInvocation) {
        let (me, path) = (self.clone(), path.to_owned());
        let options = args.try_child_value(0).map(|v| bus::dict(&v)).unwrap_or_default();
        match method {
            "GetManagedObjects" => inv.return_value(Some(&self.managed())),
            "SmartUpdate" => {
                let ata = self.tree.borrow()[&path].contains_key(ATA);
                self.checks.borrow_mut().push((path.clone(), bus::get(&options, "nowakeup").unwrap_or(false)));
                self.set(&path, if ata { ATA } else { NVME }, vec![("SmartUpdated", 1_700_000_000u64.to_variant())]);
                inv.return_value(None);
            }
            "SmartGetAttributes" => {
                let a = Props::from([("percent_used".to_owned(), 7u8.to_variant())]);
                inv.return_value(Some(&(a,).to_variant()));
            }
            "Mount" => {
                glib::spawn_future_local(async move {
                    glib::timeout_future(Duration::from_millis(200)).await;
                    let how = bus::get::<String>(&options, "options").unwrap_or_default();
                    if me.hanging.borrow().contains(&path) {
                        // Never answers.
                        std::mem::forget(inv);
                        return;
                    }
                    if let Some(u) = bus::get::<String>(&options, "as-user") {
                        me.users.borrow_mut().push(u);
                    }
                    if me.dead.borrow().contains(&path) {
                        return inv.return_dbus_error("org.freedesktop.UDisks2.Error.Failed", "wrong fs type, bad superblock");
                    }
                    let bad = me.broken.borrow().get(&path).cloned();
                    // Reading still works.
                    if let Some((name, text)) = bad.filter(|_| how != "ro") {
                        return inv.return_dbus_error(&name, &text);
                    }
                    let label: String = me.get(&path, BLOCK, "IdLabel").unwrap_or_default();
                    let dir = if label.is_empty() { me.get(&path, BLOCK, "IdUUID").unwrap_or_default() } else { label };
                    let at = me.dir.join(format!("run/media/me/{dir}"));
                    std::fs::create_dir_all(&at).expect("mount point");
                    let at = at.to_string_lossy().into_owned();
                    let mode = if how == "ro" { "ro" } else { "rw" };
                    let line = format!("1 1 8:1 / {at} {mode} - ntfs3 /dev/x {mode}\n");
                    let old = std::fs::read_to_string(me.mountinfo()).unwrap_or_default();
                    std::fs::write(me.mountinfo(), old + &line).expect("mountinfo");
                    me.mounted.borrow_mut().push((path.clone(), how));
                    me.set(&path, FILESYSTEM, vec![("MountPoints", points(&[&at]))]);
                    inv.return_value(Some(&(at,).to_variant()));
                });
            }
            "Unmount" => {
                if let Some((name, text)) = self.broken.borrow().get(&format!("unmount {path}")) {
                    return inv.return_dbus_error(name, text);
                }
                std::fs::write(self.mountinfo(), "").expect("mountinfo");
                self.set(&path, FILESYSTEM, vec![("MountPoints", points(&[]))]);
                inv.return_value(None);
            }
            _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method),
        }
    }
}

/// A computer like many: Linux, Windows beside it, a disk for data, a stick.
pub struct Sample {
    pub linux: String,
    pub root: String,
    pub windows: String,
    pub data: String,
    pub games: String,
    pub stick: String,
}

pub fn sample(f: &Rc<FakeUdisks>) -> Sample {
    let g = 1_000_000_000u64;
    let d1 = f.drive("kingston", "KINGSTON SA400M8240G", 240 * g, 0, "");
    f.ata(&d1, false);
    f.whole(&d1, "sdd", 240 * g);
    f.part(&d1, "sdd1", 1, Part { fs: "vfat", size: 2 * g, kind: ESP, mounts: &["/efi"], fstab: true, ..Part::default() });
    let root = f.part(&d1, "sdd2", 2, Part { fs: "btrfs", label: "endeavouros", size: 229 * g, mounts: &["/", "/home"], fstab: true, ..Part::default() });
    f.part(&d1, "sdd3", 3, Part { fs: "swap", size: 9 * g, ..Part::default() });
    let d2 = f.drive("intenso", "Intenso SSD", 500 * g, 0, "");
    f.ata(&d2, false);
    f.whole(&d2, "sdc", 500 * g);
    f.part(&d2, "sdc1", 1, Part { fs: "", size: 16 << 20, kind: MSR, ..Part::default() });
    let windows = f.part(&d2, "sdc2", 2, Part { size: 499 * g, ..Part::default() });
    f.part(&d2, "sdc3", 3, Part { fs: "vfat", label: "WINBOOT", size: g / 2, kind: ESP, ..Part::default() });
    let d3 = f.drive("wdc", "WDC WD10EZEX", 1000 * g, -1, "");
    f.ata(&d3, true);
    let data = f.part(&d3, "sda3", 3, Part { label: "Big2", size: 1000 * g, ..Part::default() });
    let d4 = f.drive("samsung", "Samsung SSD 980 1TB", 1000 * g, 0, "");
    f.nvme(&d4);
    let games = f.part(&d4, "nvme0n1p1", 1, Part { fs: "ext4", label: "Games", size: 1000 * g, ..Part::default() });
    let d5 = f.drive("stick", "SanDisk Ultra", 64 * g, 0, "usb");
    let stick = f.part(&d5, "sde1", 1, Part { fs: "exfat", label: "STICK", size: 64 * g, ..Part::default() });
    Sample { linux: d1, root, windows, data, games, stick }
}
