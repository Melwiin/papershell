//! How often the controller is asked for its state (USB only).
//!
//! The interval comes from the device's own description, and Linux has no
//! setting for it. The `usb_oc` kernel module changes it; its parameter lists
//! `vendor:product:interval`, for any number of devices.

use std::fs;
use std::path::Path;

use super::Found;

pub const MODULE: &str = "usb_oc";
/// What installs it.
pub const PACKAGE: &str = "usb_oc-dkms";
const PARAM: &str = "/sys/module/usb_oc/parameters/interrupt_interval_override";
const PERSISTENT: &str = "/etc/modprobe.d/usb_oc.conf";

/// Times per second, and the interval that gives it (at USB high speed).
pub const STEPS: [(u32, u8); 6] = [(250, 6), (500, 5), (1000, 4), (2000, 3), (4000, 2), (8000, 1)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    Missing,
    /// Installed, not running.
    Ready,
    Running,
}

pub fn module() -> Module {
    if Path::new(PARAM).exists() {
        return Module::Running;
    }
    let found = std::process::Command::new("modinfo")
        .arg("-n")
        .arg(MODULE)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if found { Module::Ready } else { Module::Missing }
}

/// The interval the system uses right now.
pub fn interval(c: &Found) -> Option<u8> {
    let dir = fs::read_dir(c.usb.as_ref()?).ok()?;
    // The endpoint it sends on.
    let ep = dir.flatten().find(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("ep_8")))?;
    u8::from_str_radix(fs::read_to_string(ep.path().join("bInterval")).ok()?.trim(), 16).ok()
}

pub fn hz(interval: u8) -> u32 {
    8000 >> interval.saturating_sub(1).min(15)
}

fn valid(entry: &str) -> bool {
    let p: Vec<&str> = entry.split(':').collect();
    let hex = |s: &str| s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit());
    p.len() == 3 && hex(p[0]) && hex(p[1]) && p[2].parse::<u8>().is_ok_and(|n| n > 0)
}

/// The list with this device's interval changed; everyone else's stays.
fn merged(current: &str, vendor: u16, product: u16, interval: u8) -> String {
    let id = format!("{vendor:04x}:{product:04x}:");
    let mut list: Vec<String> = current
        .trim()
        .split(',')
        .filter(|e| valid(e) && !e.to_lowercase().starts_with(&id))
        .map(str::to_owned)
        .collect();
    list.push(format!("{id}{interval}"));
    list.join(",")
}

/// What's in effect, or would be after the next start.
fn current() -> String {
    if let Ok(s) = fs::read_to_string(PARAM) {
        return s;
    }
    fs::read_to_string(PERSISTENT)
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.split_once("interrupt_interval_override=").map(|(_, v)| v.to_owned())))
        .unwrap_or_default()
}

/// Run as root, with the list as $1. Saved first, so it also holds after a restart.
const SCRIPT: &str = "set -e
printf 'options usb_oc interrupt_interval_override=%s\\n' \"$1\" > /etc/modprobe.d/usb_oc.conf
printf 'usb_oc\\n' > /etc/modules-load.d/usb_oc.conf
/usr/bin/modprobe usb_oc
printf %s \"$1\" > /sys/module/usb_oc/parameters/interrupt_interval_override";

/// The command that sets it (asks for the password; resets the controller).
pub fn command(c: &Found, interval: u8) -> Option<Vec<String>> {
    if !STEPS.iter().any(|s| s.1 == interval) {
        return None;
    }
    let list = merged(&current(), c.vendor, c.product, interval);
    let argv = ["pkexec", "/bin/sh", "-c", SCRIPT, "papershell", &list];
    Some(argv.map(String::from).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_match_their_interval() {
        for (f, i) in STEPS {
            assert_eq!(hz(i), f);
        }
    }

    #[test]
    fn other_devices_stay() {
        assert_eq!(merged("", 0x054c, 0x0ce6, 4), "054c:0ce6:4");
        assert_eq!(merged("1234:5678:1,054C:0CE6:6\n", 0x054c, 0x0ce6, 4), "1234:5678:1,054c:0ce6:4");
    }

    #[test]
    fn only_well_formed_entries_reach_the_root_command() {
        assert_eq!(merged("$(reboot),12:34:1,1234:5678:0,1234:5678:x,aaaa:bbbb:2", 1, 2, 3), "aaaa:bbbb:2,0001:0002:3");
    }
}
