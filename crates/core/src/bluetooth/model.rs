//! What BlueZ's objects mean. No D-Bus here, only reading.

use std::collections::HashMap;

use crate::bus::{Props, Tree, get};

pub const BLUEZ: &str = "org.bluez";
pub const ADAPTER: &str = "org.bluez.Adapter1";
pub const DEVICE: &str = "org.bluez.Device1";
pub const BATTERY: &str = "org.bluez.Battery1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Headphones,
    Speaker,
    Microphone,
    Gamepad,
    Keyboard,
    Mouse,
    Tablet,
    Phone,
    Computer,
    Camera,
    Printer,
    Watch,
    Other,
}

impl Kind {
    /// From BlueZ's icon names; it works them out from the device's class.
    pub fn read(icon: &str) -> Kind {
        match icon {
            "audio-headphones" | "audio-headset" => Kind::Headphones,
            "audio-card" | "audio-speakers" => Kind::Speaker,
            "audio-input-microphone" => Kind::Microphone,
            "input-gaming" => Kind::Gamepad,
            "input-keyboard" => Kind::Keyboard,
            "input-mouse" => Kind::Mouse,
            "input-tablet" => Kind::Tablet,
            "phone" => Kind::Phone,
            "computer" => Kind::Computer,
            "printer" => Kind::Printer,
            "watch" => Kind::Watch,
            _ if icon.starts_with("camera") => Kind::Camera,
            _ => Kind::Other,
        }
    }
}

/// Something going on with a device, as asked here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Connecting,
    Disconnecting,
    Pairing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub path: String,
    /// "AA:BB:CC:DD:EE:FF"
    pub address: String,
    pub name: String,
    pub kind: Kind,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    /// Percent, if it says.
    pub battery: Option<u8>,
    /// dBm, while it's in range and being looked for.
    pub signal: Option<i16>,
    pub busy: Option<Busy>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub path: String,
    pub name: String,
    pub on: bool,
    pub searching: bool,
    /// Others can find this computer.
    pub visible: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// There's a Bluetooth chip.
    pub hardware: bool,
    /// The service (BlueZ) is running.
    pub running: bool,
    /// … and is being started.
    pub starting: bool,
    pub adapter: Option<Adapter>,
    /// Paired or connected ones. Connected first, then by name.
    pub devices: Vec<Device>,
    /// Others that want to be found, strongest first.
    pub found: Vec<Device>,
    /// What didn't work: with which device, and why.
    pub failed: Option<(String, String)>,
    /// What didn't work with Bluetooth itself.
    pub problem: Option<String>,
}

impl State {
    pub fn on(&self) -> bool {
        self.adapter.as_ref().is_some_and(|a| a.on)
    }
    pub fn connected(&self) -> usize {
        self.devices.iter().filter(|d| d.connected).count()
    }
    pub fn device(&self, path: &str) -> Option<&Device> {
        self.devices.iter().chain(&self.found).find(|d| d.path == path)
    }
}

fn device(path: &str, d: &Props, battery: Option<&Props>, busy: &HashMap<String, Busy>) -> Device {
    Device {
        path: path.to_owned(),
        address: get(d, "Address").unwrap_or_default(),
        name: get(d, "Alias").or_else(|| get(d, "Name")).unwrap_or_default(),
        kind: Kind::read(&get::<String>(d, "Icon").unwrap_or_default()),
        paired: get(d, "Paired").unwrap_or(false),
        trusted: get(d, "Trusted").unwrap_or(false),
        connected: get(d, "Connected").unwrap_or(false),
        battery: battery.and_then(|b| get(b, "Percentage")),
        signal: get(d, "RSSI"),
        busy: busy.get(path).copied(),
    }
}

/// Everything except `hardware`, `starting` and what went wrong.
pub fn read(t: &Tree, busy: &HashMap<String, Busy>, running: bool) -> State {
    let mut st = State { running, ..State::default() };
    let first = t.iter().filter(|(_, o)| o.contains_key(ADAPTER)).min_by_key(|(p, _)| *p);
    let Some((path, o)) = first else { return st };
    let a = &o[ADAPTER];
    st.adapter = Some(Adapter {
        path: path.clone(),
        name: get(a, "Alias").unwrap_or_default(),
        on: get(a, "Powered").unwrap_or(false),
        searching: get(a, "Discovering").unwrap_or(false),
        visible: get(a, "Discoverable").unwrap_or(false),
    });
    for (path, o) in t {
        let Some(d) = o.get(DEVICE) else { continue };
        if get::<bool>(d, "Blocked").unwrap_or(false) {
            continue;
        }
        let dev = device(path, d, o.get(BATTERY), busy);
        if dev.paired || dev.connected {
            st.devices.push(dev);
        } else if dev.signal.is_some() && get::<String>(d, "Name").is_some_and(|n| !n.trim().is_empty()) {
            // Without a name it's only an address, and there are dozens.
            st.found.push(dev);
        }
    }
    st.devices.sort_by(|a, b| {
        b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.path.cmp(&b.path))
    });
    st.found.sort_by(|a, b| b.signal.cmp(&a.signal).then_with(|| a.path.cmp(&b.path)));
    st
}

/// BlueZ's error (its name and text) in words; `None` if the user stopped it.
pub fn explain(name: &str, text: &str) -> Option<String> {
    let has = |s: &str| text.contains(s);
    let name = name.strip_prefix("org.bluez.Error.").unwrap_or(name);
    let says = match name {
        "AuthenticationCanceled" => return None,
        "AuthenticationFailed" => "Pairing didn't work. Put the device into pairing mode and try again.",
        "AuthenticationRejected" => "The device refused to pair.",
        "AuthenticationTimeout" => "Pairing took too long.",
        "ConnectionAttemptFailed" => "The device didn't answer. Is it in pairing mode?",
        "NotReady" => "Bluetooth is off.",
        "InProgress" => "Something else is going on with this device. Try again in a moment.",
        "Blocked" => "Bluetooth is blocked (airplane mode).",
        _ if has("page-timeout") || has("Host is down") || has("connection-timeout") => "Out of reach, or switched off.",
        _ if has("canceled") || has("cancelled") => return None,
        _ if has("profile-unavailable") => "Nothing here can use this device.",
        _ if has("refused") => "The device refused the connection.",
        _ if has("key-missing") => "The device forgot this computer. Forget it here and pair again.",
        _ => "That didn't work.",
    };
    Some(says.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(Kind::read("audio-headset"), Kind::Headphones);
        assert_eq!(Kind::read("camera-photo"), Kind::Camera);
        assert_eq!(Kind::read(""), Kind::Other);
    }

    #[test]
    fn errors() {
        let e = |n, t| explain(n, t);
        assert_eq!(e("org.bluez.Error.AuthenticationCanceled", "Authentication Canceled"), None);
        assert_eq!(e("org.bluez.Error.Failed", "br-connection-canceled"), None);
        assert_eq!(e("org.bluez.Error.Failed", "br-connection-page-timeout").unwrap(), "Out of reach, or switched off.");
        assert!(e("org.bluez.Error.Failed", "le-connection-abort-by-local").is_some());
    }

    #[test]
    fn no_service() {
        let st = read(&Tree::new(), &HashMap::new(), false);
        assert!(!st.on() && st.connected() == 0);
    }
}
