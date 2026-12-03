//! What udisks' objects mean. No D-Bus here, only reading.

use std::collections::HashMap;

use gtk::glib;

use crate::bus::{Props, Tree, get, object};

pub const UDISKS: &str = "org.freedesktop.UDisks2";
pub const ROOT: &str = "/org/freedesktop/UDisks2";
pub const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
pub const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";
pub const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
pub const BLOCK: &str = "org.freedesktop.UDisks2.Block";
pub const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
pub const TABLE: &str = "org.freedesktop.UDisks2.PartitionTable";
pub const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
pub const SWAP: &str = "org.freedesktop.UDisks2.Swapspace";
pub const LOOP: &str = "org.freedesktop.UDisks2.Loop";

/// Partition types (GPT).
const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const MSR: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
const RECOVERY: &str = "de94bba4-06d1-4d22-a16a-bfd50179d6ac";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Hdd,
    Ssd,
    Nvme,
    Usb,
    Card,
    Optical,
}

impl DriveKind {
    pub fn name(self) -> &'static str {
        match self {
            DriveKind::Hdd => "Hard disk",
            DriveKind::Ssd => "SSD",
            DriveKind::Nvme => "NVMe SSD",
            DriveKind::Usb => "USB drive",
            DriveKind::Card => "Memory card",
            DriveKind::Optical => "Disc drive",
        }
    }
}

/// What the drive says about itself (SMART).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    /// It has been read at least once.
    pub known: bool,
    pub failing: bool,
    /// °C
    pub temperature: Option<i32>,
    pub hours: Option<u64>,
    pub bad_sectors: Option<u64>,
    /// NVMe: percent of its life used.
    pub worn: Option<u8>,
    /// What's critical, in its own words.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub path: String,
    pub name: String,
    pub kind: DriveKind,
    pub size: u64,
    /// Can be taken out.
    pub removable: bool,
    pub can_power_off: bool,
    pub health: Health,
    pub volumes: Vec<Volume>,
}

/// Why a volume is left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum System {
    /// Linux runs from it, or has it in /etc/fstab.
    InUse,
    /// The boot loader's.
    Boot,
    Swap,
    /// Windows keeps it for itself.
    Reserved,
}

impl System {
    pub fn name(self) -> &'static str {
        match self {
            System::InUse => "Part of this system",
            System::Boot => "Starts the computer",
            System::Swap => "Swap space",
            System::Reserved => "Reserved by Windows",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Mounting,
    Unmounting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    pub path: String,
    /// "/dev/sda3"
    pub device: String,
    pub number: u32,
    /// As the kernel calls it: "ntfs", "ext4", …; empty: none.
    pub fs: String,
    /// "FAT32", "1.0", …
    pub version: String,
    pub label: String,
    pub uuid: String,
    pub size: u64,
    pub mounts: Vec<Mount>,
    /// It can be mounted at all.
    pub mountable: bool,
    /// The device itself can't be written.
    pub locked: bool,
    pub system: Option<System>,
    /// Probably where Windows is installed.
    pub windows: bool,
    pub encrypted: bool,
    pub busy: Option<Busy>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    pub at: String,
    pub read_only: bool,
}

impl Volume {
    pub fn name(&self) -> String {
        match (self.label.is_empty(), self.fs.is_empty()) {
            (false, _) => self.label.clone(),
            (true, false) => format!("{} volume", size(self.size)),
            (true, true) => format!("{} without a file system", size(self.size)),
        }
    }

    pub fn fs_name(&self) -> String {
        fs_name(&self.fs, &self.version)
    }

    pub fn mounted(&self) -> Option<&Mount> {
        self.mounts.first()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub running: bool,
    /// Built-in ones first, by name; then removable ones.
    pub drives: Vec<Drive>,
    /// What didn't work: with which volume, and why.
    pub failed: Option<(String, String)>,
}

impl State {
    pub fn volumes(&self) -> impl Iterator<Item = &Volume> {
        self.drives.iter().flat_map(|d| &d.volumes)
    }
    pub fn volume(&self, path: &str) -> Option<&Volume> {
        self.volumes().find(|v| v.path == path)
    }
}

/// As people know it.
pub fn fs_name(fs: &str, version: &str) -> String {
    match fs {
        "" => "No file system".into(),
        "ntfs" => "NTFS".into(),
        "vfat" if version.is_empty() => "FAT".into(),
        "vfat" => version.to_owned(),
        "exfat" => "exFAT".into(),
        "btrfs" => "Btrfs".into(),
        "xfs" => "XFS".into(),
        "f2fs" => "F2FS".into(),
        "zfs_member" => "ZFS".into(),
        "apfs" => "APFS".into(),
        "hfsplus" => "HFS+".into(),
        "iso9660" => "ISO 9660".into(),
        "udf" => "UDF".into(),
        "swap" => "Swap".into(),
        "crypto_LUKS" => "Encrypted (LUKS)".into(),
        "BitLocker" => "Encrypted (BitLocker)".into(),
        "LVM2_member" => "LVM".into(),
        "linux_raid_member" => "RAID".into(),
        other => other.to_owned(),
    }
}

/// As on the box: 1 TB are 10¹² bytes.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    let (mut v, mut u) = (bytes as f64, 0);
    // 999.5 and more would round to 1000.
    while v >= 999.5 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if v < 9.95 && u > 2 { format!("{v:.1} {}", UNITS[u]) } else { format!("{v:.0} {}", UNITS[u]) }
}

/// A path as bytes with an ending zero.
fn bytes_path(v: &glib::Variant) -> Option<String> {
    let b = v.get::<Vec<u8>>()?;
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    Some(String::from_utf8_lossy(&b[..end]).into_owned()).filter(|s| !s.is_empty())
}

/// Mount points that can only be read, from /proc/self/mountinfo.
pub fn read_only_mounts(mountinfo: &str) -> Vec<String> {
    mountinfo
        .lines()
        .filter_map(|l| {
            let mut f = l.split(' ');
            let (at, options) = (f.nth(4)?, f.next()?);
            // The file system itself may be read-only, too (after the " - ").
            let own = l.split(" - ").nth(1).and_then(|r| r.split(' ').nth(2)).unwrap_or("");
            let ro = |o: &str| o.split(',').any(|x| x == "ro");
            (ro(options) || ro(own)).then(|| unescape(at))
        })
        .collect()
}

/// Spaces and the like are written as \040.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'\\').then(|| b.get(i + 1..i + 4)).flatten();
        match code.and_then(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 8).ok()) {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn health(o: &HashMap<String, Props>, worn: Option<u8>) -> Health {
    let celsius = |k: f64| (k > 0.0).then(|| (k - 273.15).round() as i32);
    if let Some(a) = o.get(ATA).filter(|a| get(a, "SmartSupported") == Some(true)) {
        let failing_now = get::<i32>(a, "SmartNumAttributesFailing").unwrap_or(0) > 0;
        return Health {
            known: get::<u64>(a, "SmartUpdated").unwrap_or(0) > 0,
            failing: get(a, "SmartFailing").unwrap_or(false) || failing_now,
            temperature: get(a, "SmartTemperature").and_then(celsius),
            hours: get::<u64>(a, "SmartPowerOnSeconds").filter(|s| *s > 0).map(|s| s / 3600),
            bad_sectors: get::<i64>(a, "SmartNumBadSectors").and_then(|n| u64::try_from(n).ok()),
            worn: None,
            warnings: Vec::new(),
        };
    }
    if let Some(n) = o.get(NVME) {
        let warnings: Vec<String> = get(n, "SmartCriticalWarning").unwrap_or_default();
        return Health {
            known: get::<u64>(n, "SmartUpdated").unwrap_or(0) > 0,
            failing: !warnings.is_empty(),
            temperature: get::<u16>(n, "SmartTemperature").and_then(|k| celsius(k as f64)),
            hours: get::<u64>(n, "SmartPowerOnHours").filter(|h| *h > 0),
            bad_sectors: None,
            worn,
            warnings,
        };
    }
    Health::default()
}

fn kind(d: &Props, o: &HashMap<String, Props>) -> DriveKind {
    let is = |k: &str| get::<bool>(d, k).unwrap_or(false);
    let media: String = get(d, "Media").unwrap_or_default();
    match () {
        _ if is("Optical") || media.starts_with("optical") => DriveKind::Optical,
        _ if get::<String>(d, "ConnectionBus").as_deref() == Some("sdio") || media.starts_with("flash") => DriveKind::Card,
        _ if get::<String>(d, "ConnectionBus").as_deref() == Some("usb") => DriveKind::Usb,
        _ if o.contains_key(NVME) => DriveKind::Nvme,
        // -1: it turns, at a speed it doesn't tell.
        _ if get::<i32>(d, "RotationRate") == Some(0) => DriveKind::Ssd,
        _ => DriveKind::Hdd,
    }
}

/// What's worth knowing besides udisks' objects.
#[derive(Default)]
pub struct Besides {
    pub busy: HashMap<String, Busy>,
    /// From [`read_only_mounts`].
    pub read_only: Vec<String>,
    /// NVMe drives' wear, by object.
    pub worn: HashMap<String, u8>,
    /// Loop devices, too (for tests with image files).
    pub loops: bool,
}

/// Where Linux itself lives.
fn of_linux(at: &str) -> bool {
    matches!(at, "/" | "/home" | "/root" | "/efi" | "/opt" | "/srv" | "/nix")
        || ["/boot", "/usr", "/var"].iter().any(|p| at == *p || at.strip_prefix(p).is_some_and(|r| r.starts_with('/')))
}

fn volume(path: &str, o: &HashMap<String, Props>, more: &Besides) -> Option<Volume> {
    let b = o.get(BLOCK)?;
    // The whole disk, with partitions on it.
    if o.contains_key(TABLE) {
        return None;
    }
    let part = o.get(PARTITION);
    let text = |k: &str| get::<String>(b, k).unwrap_or_default();
    let fs = text("IdType");
    let part_type = part.and_then(|p| get::<String>(p, "Type")).unwrap_or_default().to_lowercase();
    let mounts: Vec<Mount> = o
        .get(FILESYSTEM)
        .and_then(|f| f.get("MountPoints"))
        .map(|m| m.iter().filter_map(|v| bytes_path(&v)).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|at| Mount { read_only: more.read_only.contains(&at), at })
        .collect();
    let fstab = b.get("Configuration").is_some_and(|c| {
        c.iter().any(|e| e.try_child_value(0).is_some_and(|k| k.str() == Some("fstab")))
    });
    let own = |m: &Mount| of_linux(&m.at);
    let swap = fs == "swap" || o.contains_key(SWAP);
    let system = match () {
        _ if swap => Some(System::Swap),
        _ if part_type == ESP => Some(System::Boot),
        _ if part_type == MSR || part_type == RECOVERY => Some(System::Reserved),
        _ if fstab || mounts.iter().any(own) => Some(System::InUse),
        // udisks knows more (boot partitions without the right type).
        _ if get(b, "HintIgnore") == Some(true) => Some(System::Boot),
        _ => None,
    };
    Some(Volume {
        device: b.get("PreferredDevice").or(b.get("Device")).and_then(bytes_path)?,
        number: part.and_then(|p| get(p, "Number")).unwrap_or(0),
        version: text("IdVersion"),
        label: text("IdLabel"),
        uuid: text("IdUUID"),
        size: get(b, "Size").unwrap_or(0),
        mountable: o.contains_key(FILESYSTEM),
        locked: get(b, "ReadOnly").unwrap_or(false),
        encrypted: matches!(fs.as_str(), "crypto_LUKS" | "BitLocker"),
        windows: false,
        busy: more.busy.get(path).copied(),
        path: path.to_owned(),
        fs,
        mounts,
        system,
    })
}

pub fn read(t: &Tree, more: &Besides, running: bool) -> State {
    let mut drives: Vec<Drive> = t
        .iter()
        .filter_map(|(path, o)| {
            let d = o.get(DRIVE)?;
            let word = |k: &str| get::<String>(d, k).unwrap_or_default();
            let (vendor, model) = (word("Vendor"), word("Model"));
            let name = match (vendor.trim(), model.trim()) {
                ("", "") => "Drive".to_owned(),
                ("", m) => m.to_owned(),
                (v, m) if m.starts_with(v) => m.to_owned(),
                (v, m) => format!("{v} {m}").trim().to_owned(),
            };
            let is = |k: &str| get::<bool>(d, k).unwrap_or(false);
            Some(Drive {
                path: path.clone(),
                name,
                kind: kind(d, o),
                size: get(d, "Size").unwrap_or(0),
                removable: is("Removable") || is("MediaRemovable"),
                can_power_off: is("CanPowerOff"),
                health: health(o, more.worn.get(path).copied()),
                volumes: Vec::new(),
            })
        })
        .collect();
    for (path, o) in t {
        let Some(b) = o.get(BLOCK) else { continue };
        let Some(v) = volume(path, o, more) else { continue };
        match object(b, "Drive").and_then(|d| drives.iter_mut().find(|x| x.path == d)) {
            Some(d) => d.volumes.push(v),
            None if more.loops && o.contains_key(LOOP) && v.mountable => drives.push(Drive {
                path: path.clone(),
                name: "Image file".into(),
                kind: DriveKind::Ssd,
                size: v.size,
                removable: false,
                can_power_off: false,
                health: Health::default(),
                volumes: vec![v],
            }),
            None => {}
        }
    }
    for d in &mut drives {
        d.volumes.sort_by(|a, b| a.number.cmp(&b.number).then_with(|| a.device.cmp(&b.device)));
        // Windows' own partition is beside the one that starts it.
        let starts = d.volumes.iter().any(|v| v.system == Some(System::Boot));
        let biggest = d.volumes.iter().filter(|v| v.fs == "ntfs" && v.system.is_none()).map(|v| v.size).max();
        for v in &mut d.volumes {
            v.windows = v.fs == "ntfs" && v.system.is_none() && starts && Some(v.size) == biggest;
        }
    }
    // An empty card reader or disc drive isn't worth a place.
    drives.retain(|d| !d.volumes.is_empty() || d.size > 0);
    drives.sort_by(|a, b| {
        a.removable.cmp(&b.removable).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.path.cmp(&b.path))
    });
    State { running, drives, failed: None }
}

/// udisks' error (its name and text) in words; `None` if the user stopped it.
pub fn explain(name: &str, text: &str) -> Option<String> {
    let name = name.strip_prefix("org.freedesktop.UDisks2.Error.").unwrap_or(name);
    let t = text.to_lowercase();
    let has = |s: &str| t.contains(s);
    Some(
        match name {
            "NotAuthorizedDismissed" | "Cancelled" => return None,
            "NotAuthorized" | "NotAuthorizedCanObtain" => "That needs the administrator's password.",
            "DeviceBusy" => "Something is still using it. Close its files and folders, then try again.",
            "AlreadyMounted" => "It's mounted already.",
            "Timedout" => "The drive didn't answer in time.",
            _ if has("target is busy") || has("device is busy") => {
                "Something is still using it. Close its files and folders, then try again."
            }
            _ if has("hibernat") => "Windows is hibernated. Start Windows and shut it down completely.",
            _ if has("unclean") || has("dirty") || has("force") && has("flag") => "It wasn't shut down cleanly.",
            _ if has("unknown filesystem type") => "This system can't read that file system.",
            _ if has("wrong fs type") || has("bad superblock") || has("structure needs cleaning") => {
                "It's damaged, or its file system isn't what it seems."
            }
            _ if has("i/o error") || has("input/output error") => "The drive has read errors. It may be failing.",
            _ => "That didn't work.",
        }
        .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        let of = |n: u64| size(n);
        assert_eq!([of(0), of(16 << 20), of(524_288_000), of(1_000_204_886_016), of(240_057_409_536)], ["0 B", "17 MB", "524 MB", "1.0 TB", "240 GB"]);
        assert_eq!([of(999_600_000_000), of(2_000_398_934_016), of(9_960_000_000)], ["1.0 TB", "2.0 TB", "10 GB"]);
    }

    #[test]
    fn file_systems() {
        assert_eq!(fs_name("vfat", "FAT32"), "FAT32");
        assert_eq!([fs_name("ntfs", ""), fs_name("ext4", "1.0"), fs_name("", "")], ["NTFS", "ext4", "No file system"]);
    }

    #[test]
    fn linux_itself() {
        assert!(["/", "/home", "/boot/efi", "/var/log", "/usr"].iter().all(|p| of_linux(p)));
        assert!(!["/run/media/me/Games", "/mnt/x", "/home/me/Games", "/variety", "/data"].iter().any(|p| of_linux(p)));
    }

    #[test]
    fn mountinfo() {
        let text = "36 35 98:0 / /run/media/me/My\\040Disk ro,noatime master:1 - ntfs3 /dev/sda3 rw\n\
                    37 35 98:1 / /data rw,noatime - ext4 /dev/sdb1 ro,errors=remount-ro\n\
                    38 35 98:2 / /home rw shared:1 - btrfs /dev/sdc1 rw,compress\nodd\n";
        assert_eq!(read_only_mounts(text), ["/run/media/me/My Disk", "/data"]);
        assert_eq!(unescape("a\\134b\\9"), "a\\b\\9");
    }

    #[test]
    fn errors() {
        let e = |n: &str, t: &str| explain(&format!("org.freedesktop.UDisks2.Error.{n}"), t);
        assert_eq!(e("NotAuthorizedDismissed", "x"), None);
        assert!(e("DeviceBusy", "").unwrap().contains("still using"));
        assert!(e("Failed", "Error mounting /dev/sda3: volume is dirty and \"force\" flag is not set!").unwrap().contains("cleanly"));
        assert!(e("Failed", "Error mounting: wrong fs type, bad option, bad superblock").unwrap().contains("damaged"));
        assert!(e("Failed", "Windows is hibernated, refused to mount.").unwrap().contains("Windows"));
        assert_eq!(e("Whatever", "x").unwrap(), "That didn't work.");
    }

    #[test]
    fn nothing_there() {
        assert!(read(&Tree::new(), &Besides::default(), false).drives.is_empty());
    }
}
