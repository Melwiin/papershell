//! What NetworkManager's objects mean. No D-Bus here, only reading.

use std::collections::HashMap;

use crate::bus::{Props, Tree, get, object, objects};

pub const NM: &str = "org.freedesktop.NetworkManager";
pub const MANAGER: &str = "/org/freedesktop/NetworkManager";
pub const SETTINGS: &str = "/org/freedesktop/NetworkManager/Settings";
pub const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
pub const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
pub const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
pub const ACCESS_POINT: &str = "org.freedesktop.NetworkManager.AccessPoint";
pub const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
pub const CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";

/// A connection's settings: section → key → value.
pub type Settings = HashMap<String, Props>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connectivity {
    #[default]
    Unknown,
    /// Not connected.
    None,
    /// A page wants something first (hotel, train).
    Portal,
    /// Connected, but not to the internet.
    Limited,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// No cable, radio off, not managed.
    #[default]
    Unavailable,
    Disconnected,
    Connecting,
    Connected,
}

impl Link {
    pub fn from_state(n: u32) -> Link {
        match n {
            30 | 110 | 120 => Link::Disconnected,
            40..=90 => Link::Connecting,
            100 => Link::Connected,
            _ => Link::Unavailable,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    /// Encrypted, without a password.
    Owe,
    Wep,
    /// WPA or WPA2, perhaps WPA3 as well.
    Psk,
    /// WPA3 only.
    Sae,
    /// User name and password (802.1X).
    Enterprise,
}

impl Security {
    pub fn read(flags: u32, wpa: u32, rsn: u32) -> Security {
        let all = wpa | rsn;
        match () {
            _ if all & 0x100 != 0 => Security::Psk,
            _ if all & 0x400 != 0 => Security::Sae,
            _ if all & (0x200 | 0x2000) != 0 => Security::Enterprise,
            _ if all & 0x1800 != 0 => Security::Owe,
            _ if flags & 1 != 0 => Security::Wep,
            _ => Security::Open,
        }
    }

    pub fn needs_password(self) -> bool {
        matches!(self, Security::Wep | Security::Psk | Security::Sae)
    }

    /// NetworkManager's name for it.
    pub fn key_mgmt(self) -> Option<&'static str> {
        match self {
            Security::Open => None,
            Security::Owe => Some("owe"),
            Security::Wep => Some("none"),
            Security::Psk => Some("wpa-psk"),
            Security::Sae => Some("sae"),
            Security::Enterprise => Some("wpa-eap"),
        }
    }

    /// Why this can't be a password, if it can't.
    pub fn complain(self, password: &str) -> Option<&'static str> {
        let hex = |n| password.len() == n && password.bytes().all(|b| b.is_ascii_hexdigit());
        match self {
            Security::Psk if (8..=63).contains(&password.len()) || hex(64) => None,
            Security::Psk => Some("The password has 8 to 63 characters."),
            Security::Sae if password.is_empty() => Some("Enter the password."),
            Security::Wep if [5, 13].contains(&password.len()) || hex(10) || hex(26) => None,
            Security::Wep => Some("A WEP key has 5 or 13 characters."),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wired {
    pub path: String,
    pub interface: String,
    pub link: Link,
    /// Mbit/s.
    pub speed: u32,
    pub address: Option<String>,
    pub name: Option<String>,
    /// The saved connection in use.
    pub connection: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub path: String,
    pub interface: String,
    pub link: Link,
    /// kbit/s.
    pub bitrate: u32,
    pub address: Option<String>,
    /// What it's connected (or connecting) to.
    pub active: Option<ActiveWifi>,
    pub last_scan: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveWifi {
    pub path: String,
    pub connection: String,
    pub ssid: Vec<u8>,
    pub access_point: Option<String>,
}

/// One network; its access points are merged.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub ssid: Vec<u8>,
    pub name: String,
    /// Percent, of the strongest access point.
    pub strength: u8,
    /// MHz, of the strongest access point (or the one in use).
    pub frequency: u32,
    pub security: Security,
    /// The strongest access point.
    pub access_point: String,
    pub saved: Option<String>,
    pub link: Link,
}

impl Network {
    /// 0 to 4.
    pub fn bars(&self) -> u32 {
        bars(self.strength)
    }
}

pub fn bars(strength: u8) -> u32 {
    match strength {
        0..=4 => 0,
        5..=29 => 1,
        30..=54 => 2,
        55..=74 => 3,
        _ => 4,
    }
}

/// "2.4 GHz"
pub fn band(mhz: u32) -> &'static str {
    match mhz {
        0 => "",
        1..3000 => "2.4 GHz",
        3000..5900 => "5 GHz",
        _ => "6 GHz",
    }
}

/// A connection NetworkManager remembers.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub path: String,
    pub name: String,
    /// "802-11-wireless", "802-3-ethernet", "vpn", …
    pub kind: String,
    pub ssid: Option<Vec<u8>>,
    pub autoconnect: bool,
    /// Seconds since 1970; 0 = never.
    pub last_used: u64,
    /// Our own network, not one to join.
    pub hotspot: bool,
}

/// A VPN that's set up.
#[derive(Clone, Debug, PartialEq)]
pub struct Vpn {
    /// The saved connection.
    pub path: String,
    pub name: String,
    pub link: Link,
    /// The connection in use.
    pub active: Option<String>,
    pub wireguard: bool,
    pub autoconnect: bool,
}

/// Our own network.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnNetwork {
    pub path: String,
    pub hotspot: super::hotspot::Hotspot,
    pub link: Link,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// NetworkManager is running.
    pub running: bool,
    pub wifi_on: bool,
    /// Switched off in hardware (airplane key, BIOS).
    pub wifi_blocked: bool,
    pub connectivity: Connectivity,
    pub check_uri: String,
    pub wired: Vec<Wired>,
    pub wifi: Option<Wifi>,
    /// Connected first, then known ones, then by strength.
    pub networks: Vec<Network>,
    pub saved: Vec<Saved>,
    pub hotspot: Option<OwnNetwork>,
    pub vpns: Vec<Vpn>,
    /// Which VPN didn't connect, and why.
    pub vpn_failed: Option<(String, String)>,
    /// Connecting took place, and why it didn't work.
    pub failed: Option<(Vec<u8>, String)>,
}

impl State {
    /// The network the Wi-Fi is connected (or connecting) to.
    pub fn current(&self) -> Option<&Network> {
        let a = self.wifi.as_ref()?.active.as_ref()?;
        self.networks.iter().find(|n| n.ssid == a.ssid)
    }

    pub fn cable(&self) -> Option<&Wired> {
        self.wired.iter().find(|w| w.link == Link::Connected)
    }

    /// The device that uses a saved connection.
    pub fn used_by(&self, connection: &str) -> Option<String> {
        let wired = self.wired.iter().find(|w| w.connection.as_deref() == Some(connection)).map(|w| w.path.clone());
        wired.or_else(|| {
            let w = self.wifi.as_ref()?;
            (w.active.as_ref()?.connection == connection).then(|| w.path.clone())
        })
    }

    pub fn network(&self, ssid: &[u8]) -> Option<&Network> {
        self.networks.iter().find(|n| n.ssid == ssid)
    }
}

pub fn name(ssid: &[u8]) -> String {
    String::from_utf8_lossy(ssid).into_owned()
}

fn bytes(p: &Props, key: &str) -> Option<Vec<u8>> {
    get::<Vec<u8>>(p, key).filter(|v| v.iter().any(|b| *b != 0))
}

pub fn ssid_of(s: &Settings) -> Option<Vec<u8>> {
    bytes(s.get("802-11-wireless")?, "ssid")
}

fn mode_of(s: &Settings) -> String {
    s.get("802-11-wireless").and_then(|w| get::<String>(w, "mode")).unwrap_or_else(|| "infrastructure".into())
}

fn address(t: &Tree, dev: &Props) -> Option<String> {
    let config = t.get(&object(dev, "Ip4Config")?)?.get(IP4)?;
    let first = config.get("AddressData")?.iter().next()?;
    crate::bus::dict(&first).get("address")?.str().map(str::to_owned)
}

pub fn read(t: &Tree, saved: &HashMap<String, Settings>, running: bool) -> State {
    let mut st = State { running, ..State::default() };
    let Some(m) = t.get(MANAGER).and_then(|o| o.get(NM)) else { return st };
    st.wifi_on = get(m, "WirelessEnabled").unwrap_or(false);
    st.wifi_blocked = !get(m, "WirelessHardwareEnabled").unwrap_or(true);
    st.check_uri = get(m, "ConnectivityCheckUri").unwrap_or_default();
    st.connectivity = match get::<u32>(m, "Connectivity") {
        Some(1) => Connectivity::None,
        Some(2) => Connectivity::Portal,
        Some(3) => Connectivity::Limited,
        Some(4) => Connectivity::Full,
        _ => Connectivity::Unknown,
    };

    st.saved = saved
        .iter()
        .filter_map(|(path, s)| {
            let c = s.get("connection")?;
            let kind: String = get(c, "type")?;
            (kind != "loopback").then(|| Saved {
                path: path.clone(),
                name: get(c, "id").unwrap_or_default(),
                ssid: ssid_of(s),
                autoconnect: get(c, "autoconnect").unwrap_or(true),
                last_used: get(c, "timestamp").unwrap_or(0),
                hotspot: super::hotspot::is(s),
                kind,
            })
        })
        .collect();
    st.saved.sort_by(|a, b| b.last_used.cmp(&a.last_used).then_with(|| a.name.cmp(&b.name)));

    let mut devices = objects(m, "Devices");
    devices.sort();
    for path in devices {
        let Some(o) = t.get(&path) else { continue };
        let Some(d) = o.get(DEVICE) else { continue };
        let interface: String = get(d, "Interface").unwrap_or_default();
        let link = Link::from_state(get(d, "State").unwrap_or(0));
        let up = link == Link::Connected;
        let active = object(d, "ActiveConnection").and_then(|p| Some((t.get(&p)?.get(ACTIVE)?, p)));
        match get::<u32>(d, "DeviceType") {
            // Real network cards; virtual ones (containers, bridges) have no driver of their own.
            Some(1) if o.contains_key(WIRED) && !interface.starts_with("veth") => st.wired.push(Wired {
                speed: get(&o[WIRED], "Speed").unwrap_or(0),
                address: up.then(|| address(t, d)).flatten(),
                name: active.as_ref().and_then(|(a, _)| get(a, "Id")),
                connection: active.and_then(|(a, _)| object(a, "Connection")),
                path,
                interface,
                link,
            }),
            Some(2) if st.wifi.is_none() => {
                let Some(w) = o.get(WIRELESS) else { continue };
                let access_point = object(w, "ActiveAccessPoint");
                let active = active.and_then(|(a, p)| {
                    let connection = object(a, "Connection")?;
                    let from_ap = access_point
                        .as_ref()
                        .and_then(|p| bytes(t.get(p)?.get(ACCESS_POINT)?, "Ssid"));
                    let ssid = saved.get(&connection).and_then(ssid_of).or(from_ap)?;
                    Some(ActiveWifi { path: p, connection, ssid, access_point: access_point.clone() })
                });
                st.networks = networks(t, w, &active, link, saved);
                st.wifi = Some(Wifi {
                    bitrate: get(w, "Bitrate").unwrap_or(0),
                    last_scan: get(w, "LastScan").unwrap_or(-1),
                    address: up.then(|| address(t, d)).flatten(),
                    active,
                    path,
                    interface,
                    link,
                });
            }
            _ => {}
        }
    }

    let own = st.saved.iter().find(|c| c.hotspot).and_then(|c| Some((c.path.clone(), saved.get(&c.path)?)));
    st.hotspot = own.and_then(|(path, s)| {
        let used = st.wifi.as_ref().filter(|w| w.active.as_ref().is_some_and(|a| a.connection == path));
        let link = used.map_or(Link::Disconnected, |w| w.link);
        Some(OwnNetwork { path, hotspot: super::hotspot::read(s)?, link })
    });
    let in_use = |path: &str| {
        t.iter().find_map(|(p, o)| {
            let a = o.get(ACTIVE)?;
            (object(a, "Connection")? == path).then(|| (p.clone(), get::<u32>(a, "State").unwrap_or(0)))
        })
    };
    st.vpns = st
        .saved
        .iter()
        .filter(|c| c.kind == "vpn" || c.kind == "wireguard")
        .map(|c| {
            let used = in_use(&c.path);
            Vpn {
                path: c.path.clone(),
                name: c.name.clone(),
                link: match &used {
                    Some((_, 1)) => Link::Connecting,
                    Some((_, 2)) => Link::Connected,
                    _ => Link::Disconnected,
                },
                active: used.map(|(p, _)| p),
                wireguard: c.kind == "wireguard",
                autoconnect: c.autoconnect,
            }
        })
        .collect();
    st.vpns.sort_by_key(|v| v.name.to_lowercase());
    st
}

fn networks(
    t: &Tree,
    wifi: &Props,
    active: &Option<ActiveWifi>,
    link: Link,
    saved: &HashMap<String, Settings>,
) -> Vec<Network> {
    let mut list: Vec<Network> = Vec::new();
    for path in objects(wifi, "AccessPoints") {
        let Some(ap) = t.get(&path).and_then(|o| o.get(ACCESS_POINT)) else { continue };
        // Hidden ones announce themselves without a name.
        let Some(ssid) = bytes(ap, "Ssid") else { continue };
        let n = |k| get::<u32>(ap, k).unwrap_or(0);
        let strength = get::<u8>(ap, "Strength").unwrap_or(0);
        let security = Security::read(n("Flags"), n("WpaFlags"), n("RsnFlags"));
        let in_use = active.as_ref().is_some_and(|a| a.access_point.as_ref() == Some(&path));
        match list.iter_mut().find(|x| x.ssid == ssid) {
            Some(x) => {
                if strength > x.strength || in_use {
                    (x.frequency, x.security) = (n("Frequency"), security);
                    x.access_point = path;
                }
                x.strength = x.strength.max(strength);
            }
            None => {
                let known = |(_, s): &(&String, &Settings)| {
                    ssid_of(s).as_ref() == Some(&ssid) && mode_of(s) == "infrastructure"
                };
                // Several profiles for one network: the one used last.
                let used = |s: &Settings| s.get("connection").and_then(|c| get::<u64>(c, "timestamp")).unwrap_or(0);
                list.push(Network {
                    name: name(&ssid),
                    strength,
                    frequency: n("Frequency"),
                    security,
                    access_point: path,
                    saved: saved.iter().filter(known).max_by_key(|(_, s)| used(s)).map(|(p, _)| p.clone()),
                    link: match active {
                        Some(a) if a.ssid == ssid => link,
                        _ => Link::Disconnected,
                    },
                    ssid,
                });
            }
        }
    }
    let rank = |n: &Network| match n.link {
        Link::Connected | Link::Connecting => 0,
        _ if n.saved.is_some() => 1,
        _ => 2,
    };
    list.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.bars().cmp(&a.bars()))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

/// Why the device gave up (NMDeviceStateReason).
pub fn reason(n: u32) -> &'static str {
    match n {
        7 | 9 | 10 => "The password doesn't work.",
        8 => "The network refused the connection.",
        11 => "The network didn't answer in time.",
        15..=17 => "The network gave no address.",
        5 | 6 => "The network's address can't be used.",
        18 | 19 => "Sharing the connection didn't work. Is dnsmasq installed?",
        53 => "The network is out of reach.",
        _ => "Connecting didn't work.",
    }
}

/// Why a VPN gave up (NMActiveConnectionStateReason); `None`: it was meant to.
pub fn vpn_reason(n: u32) -> Option<&'static str> {
    Some(match n {
        2 | 11 => return None,
        6 | 7 => "The VPN didn't answer in time.",
        9 => "Its password isn't stored in NetworkManager.",
        10 => "The VPN refused the login.",
        3 => "The connection below it was lost.",
        _ => "The VPN didn't connect.",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security() {
        assert_eq!(Security::read(0, 0, 0), Security::Open);
        assert_eq!(Security::read(1, 0, 0), Security::Wep);
        assert_eq!(Security::read(1, 0, 0x188), Security::Psk);
        assert_eq!(Security::read(1, 0, 0x588), Security::Psk); // WPA2 + WPA3
        assert_eq!(Security::read(1, 0, 0x488), Security::Sae);
        assert_eq!(Security::read(1, 0, 0x288), Security::Enterprise);
        assert_eq!(Security::read(0, 0, 0x888), Security::Owe);
    }

    #[test]
    fn passwords() {
        assert!(Security::Psk.complain("1234567").is_some());
        assert!(Security::Psk.complain("12345678").is_none());
        assert!(Security::Psk.complain(&"a".repeat(64)).is_none()); // a raw key
        assert!(Security::Psk.complain(&"z".repeat(64)).is_some());
        assert!(Security::Sae.complain("x").is_none());
        assert!(Security::Wep.complain("abcde").is_none());
        assert!(Security::Wep.complain("abcdef").is_some());
    }

    #[test]
    fn strength() {
        assert_eq!([0, 5, 40, 60, 100].map(bars), [0, 1, 2, 3, 4]);
        assert_eq!([2412, 5180, 5955].map(band), ["2.4 GHz", "5 GHz", "6 GHz"]);
    }

    #[test]
    fn nothing_running() {
        let st = read(&Tree::new(), &HashMap::new(), false);
        assert!(!st.running && st.networks.is_empty() && st.current().is_none());
    }
}
