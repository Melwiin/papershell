//! PlayStation 5 controllers (DualSense and DualSense Edge).
//!
//! * this file finds them in sysfs,
//! * [`report`] reads what they send and writes what they're told
//!   (through hidraw, which a logged-in user may open; no root),
//! * [`rate`] is about how often they're asked (which does need root).

pub mod rainbow;
pub mod rate;
pub mod report;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::config::Controller as Settings;

const SONY: u16 = 0x054c;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    DualSense,
    Edge,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::DualSense => "DualSense",
            Model::Edge => "DualSense Edge",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bus {
    Usb,
    Bluetooth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub model: Model,
    pub bus: Bus,
    pub vendor: u16,
    pub product: u16,
    /// Its address, which stays the same however it's connected.
    pub mac: String,
    pub hidraw: PathBuf,
    /// `/sys/bus/hid/devices/…`
    pub sys: PathBuf,
    /// The USB interface in sysfs (USB only).
    pub usb: Option<PathBuf>,
}

/// Every connected controller. `PAPERSHELL_CONTROLLER=none|fake` is for tests.
pub fn find() -> Vec<Found> {
    match std::env::var("PAPERSHELL_CONTROLLER").as_deref() {
        Ok("none") => return Vec::new(),
        Ok("fake") => {
            return vec![Found {
                model: Model::DualSense,
                bus: Bus::Usb,
                vendor: SONY,
                product: 0x0ce6,
                mac: "00:00:00:00:00:00".into(),
                hidraw: "/dev/null".into(),
                sys: "/nonexistent".into(),
                usb: None,
            }];
        }
        _ => {}
    }
    let Ok(dir) = fs::read_dir("/sys/bus/hid/devices") else { return Vec::new() };
    let mut out: Vec<Found> = dir.flatten().filter_map(|e| read(&e.path())).collect();
    out.sort_by(|a, b| a.sys.cmp(&b.sys));
    out
}

/// "0003:054C:0CE6.000D"
fn ids(name: &str) -> Option<(Bus, u16, Model)> {
    let mut parts = name.split([':', '.']).map(|p| u16::from_str_radix(p, 16));
    let (bus, vendor, product) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
    let bus = match bus {
        3 => Bus::Usb,
        5 => Bus::Bluetooth,
        _ => return None,
    };
    let model = match (vendor, product) {
        (SONY, 0x0ce6) => Model::DualSense,
        (SONY, 0x0df2) => Model::Edge,
        _ => return None,
    };
    Some((bus, product, model))
}

fn read(sys: &Path) -> Option<Found> {
    let (bus, product, model) = ids(sys.file_name()?.to_str()?)?;
    let raw = fs::read_dir(sys.join("hidraw")).ok()?.flatten().next()?;
    let uevent = fs::read_to_string(sys.join("uevent")).ok()?;
    let mac = uevent.lines().find_map(|l| l.strip_prefix("HID_UNIQ=")).unwrap_or_default().to_owned();
    let usb = fs::canonicalize(sys).ok().and_then(|p| p.parent().map(Path::to_owned)).filter(|_| bus == Bus::Usb);
    Some(Found {
        model,
        bus,
        vendor: SONY,
        product,
        mac,
        hidraw: Path::new("/dev").join(raw.file_name()),
        sys: sys.to_owned(),
        usb,
    })
}

impl Found {
    /// Percent, and whether it's charging (or full).
    pub fn battery(&self) -> Option<(u32, bool)> {
        let dir = fs::read_dir(self.sys.join("power_supply")).ok()?.flatten().next()?.path();
        let get = |f: &str| fs::read_to_string(dir.join(f)).ok().map(|s| s.trim().to_owned());
        Some((get("capacity")?.parse().ok()?, matches!(get("status")?.as_str(), "Charging" | "Full")))
    }

    /// The firmware, as the driver reports it.
    pub fn firmware(&self) -> Option<String> {
        fs::read_to_string(self.sys.join("firmware_version")).ok().map(|s| s.trim().trim_start_matches("0x").to_owned())
    }

    /// For setting the light many times.
    pub fn lamp(&self) -> io::Result<Lamp> {
        Ok(Lamp { file: OpenOptions::new().read(true).write(true).open(&self.hidraw)?, bus: self.bus })
    }

    fn fake(&self) -> bool {
        self.hidraw == Path::new("/dev/null")
    }

    pub fn open_to_read(&self) -> io::Result<File> {
        File::open(&self.hidraw)
    }

    fn send(&self, body: &report::Output) -> io::Result<()> {
        if self.fake() {
            return Ok(());
        }
        let mut f = OpenOptions::new().read(true).write(true).open(&self.hidraw)?;
        f.write_all(&body.wire(self.bus))
    }

    /// Make it match `new`. Parts that are left to the system are only touched
    /// if `old` had changed them.
    pub fn apply(&self, new: &Settings, old: Option<&Settings>) -> io::Result<()> {
        match report::Output::from(new, old, self.battery().map(|b| b.0)) {
            Some(o) => self.send(&o),
            None => Ok(()),
        }
    }

    /// 0–255 each; both 0 stops it.
    pub fn rumble(&self, strong: u8, weak: u8) -> io::Result<()> {
        self.send(&report::Output::rumble(strong, weak))
    }
}

pub struct Lamp {
    file: File,
    bus: Bus,
}

impl Lamp {
    pub fn set(&mut self, rgb: (u8, u8, u8)) -> io::Result<()> {
        self.file.write_all(&report::Output::lamp(rgb).wire(self.bus))
    }
}

/// Read one report. Blocks until there is one.
pub fn next(f: &mut File, buf: &mut [u8; 128]) -> io::Result<Option<report::Input>> {
    match f.read(buf)? {
        0 => Err(io::ErrorKind::UnexpectedEof.into()),
        n => Ok(report::Input::parse(&buf[..n])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_sysfs() {
        assert_eq!(ids("0003:054C:0CE6.000D"), Some((Bus::Usb, 0x0ce6, Model::DualSense)));
        assert_eq!(ids("0005:054C:0DF2.0001"), Some((Bus::Bluetooth, 0x0df2, Model::Edge)));
        assert_eq!(ids("0003:046D:C539.0006"), None);
        assert_eq!(ids("0003:054C:09CC.0006"), None); // PS4
        assert_eq!(ids("nonsense"), None);
    }

    /// With a controller connected: `cargo test -p papershell-core real_controller -- --ignored --nocapture`
    /// Sets the light and the triggers, asks the triggers whether they noticed, and undoes it.
    #[test]
    #[ignore]
    fn real_controller() {
        use crate::config::Trigger;
        let c = find().into_iter().next().expect("no controller");
        println!("{c:?}\nbattery {:?}, firmware {:?}, interval {:?}", c.battery(), c.firmware(), rate::interval(&c));
        // The state of the trigger motors, as the controller reports it.
        let motors = || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            let (mut f, mut buf) = (c.open_to_read().unwrap(), [0u8; 128]);
            f.read(&mut buf).unwrap();
            let d = if c.bus == Bus::Usb { 1 } else { 2 };
            (buf[d + 41], buf[d + 42], buf[d + 47])
        };
        let before = motors();
        let on = Settings {
            light: "color".into(),
            color: "#ff5a00".into(),
            right_trigger: Trigger { effect: "click".into(), strength: 8, start: 3 },
            left_trigger: Trigger { effect: "resistance".into(), strength: 8, start: 3 },
            ..Default::default()
        };
        c.apply(&on, None).unwrap();
        let during = motors();
        c.apply(&Settings::default(), Some(&on)).unwrap();
        println!("before {before:x?} during {during:x?} after {:x?}", motors());
        assert_ne!(before, during);
    }
}
