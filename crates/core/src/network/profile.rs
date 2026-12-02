//! The parts of a saved connection that people change.

use std::net::Ipv4Addr;

use gtk::glib;
use gtk::glib::prelude::*;

use super::model::Settings;
use crate::bus::{Props, dict, get};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metered {
    Guess,
    Yes,
    No,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ipv4 {
    pub manual: bool,
    /// "192.168.1.20/24"
    pub address: String,
    pub gateway: String,
    /// Empty with an automatic address: the network's own.
    pub dns: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub kind: String,
    pub autoconnect: bool,
    /// Higher goes first when several networks are in range.
    pub priority: i32,
    pub metered: Metered,
    /// Wi-Fi: show a random hardware address, always the same one here.
    pub random_mac: bool,
    /// Wi-Fi with a password we could look up.
    pub has_password: bool,
    /// Wi-Fi without any.
    pub open: bool,
    /// Wi-Fi that doesn't announce its name.
    pub hidden: bool,
    pub ipv4: Ipv4,
}

fn addr(s: &str) -> Option<Ipv4Addr> {
    s.trim().parse().ok()
}

/// "192.168.1.20/24"; 24 if it's left out.
fn parse_address(s: &str) -> Option<(Ipv4Addr, u32)> {
    let (a, p) = s.trim().split_once('/').unwrap_or((s.trim(), "24"));
    let prefix: u32 = p.trim().parse().ok().filter(|p| (1..=32).contains(p))?;
    Some((addr(a)?, prefix))
}

pub fn split_dns(s: &str) -> Vec<String> {
    s.split([',', ' ', ';']).map(str::trim).filter(|x| !x.is_empty()).map(str::to_owned).collect()
}

impl Ipv4 {
    /// What's wrong with it.
    pub fn complain(&self) -> Option<&'static str> {
        if self.dns.iter().any(|d| addr(d).is_none()) {
            return Some("DNS servers look like 1.1.1.1, separated by commas.");
        }
        if !self.manual {
            return None;
        }
        let Some((a, prefix)) = parse_address(&self.address) else {
            return Some("The address looks like 192.168.1.20/24.");
        };
        if self.gateway.trim().is_empty() {
            return None;
        }
        let Some(g) = addr(&self.gateway) else { return Some("The gateway looks like 192.168.1.1.") };
        let net = |x: Ipv4Addr| u32::from(x) >> (32 - prefix);
        if g == a {
            Some("The gateway can't be this computer.")
        } else if prefix < 32 && net(g) != net(a) {
            Some("The gateway isn't in that network.")
        } else {
            None
        }
    }
}

pub fn read(s: &Settings) -> Option<Profile> {
    let empty = Props::new();
    let sec = |k: &str| s.get(k).unwrap_or(&empty);
    let (c, ip, wifi) = (s.get("connection")?, sec("ipv4"), sec("802-11-wireless"));
    let address = ip.get("address-data").and_then(|v| v.iter().next()).map(|v| dict(&v));
    let address = address.and_then(|a| Some(format!("{}/{}", get::<String>(&a, "address")?, get::<u32>(&a, "prefix")?)));
    // Older connections only have the numbers, in network order.
    let old_dns = || get::<Vec<u32>>(ip, "dns").unwrap_or_default().iter().map(|n| Ipv4Addr::from(n.to_ne_bytes()).to_string()).collect();
    Some(Profile {
        name: get(c, "id").unwrap_or_default(),
        kind: get(c, "type").unwrap_or_default(),
        autoconnect: get(c, "autoconnect").unwrap_or(true),
        priority: get(c, "autoconnect-priority").unwrap_or(0),
        metered: match get::<i32>(c, "metered") {
            Some(1) => Metered::Yes,
            Some(2) => Metered::No,
            _ => Metered::Guess,
        },
        random_mac: get::<String>(wifi, "assigned-mac-address").is_some_and(|m| m == "random" || m == "stable"),
        has_password: matches!(
            get::<String>(sec("802-11-wireless-security"), "key-mgmt").as_deref(),
            Some("wpa-psk" | "sae")
        ),
        open: s.contains_key("802-11-wireless") && !s.contains_key("802-11-wireless-security"),
        hidden: get(wifi, "hidden").unwrap_or(false),
        ipv4: Ipv4 {
            manual: get::<String>(ip, "method").as_deref() == Some("manual"),
            address: address.unwrap_or_default(),
            gateway: get(ip, "gateway").unwrap_or_default(),
            dns: get::<Vec<String>>(ip, "dns-data").unwrap_or_else(old_dns),
        },
    })
}

/// The settings with the profile's changes; everything else stays.
pub fn write(s: &Settings, p: &Profile) -> Settings {
    let mut out = s.clone();
    let c = out.entry("connection".into()).or_default();
    c.insert("autoconnect".into(), p.autoconnect.to_variant());
    c.insert("autoconnect-priority".into(), p.priority.to_variant());
    let metered = match p.metered {
        Metered::Guess => 0i32,
        Metered::Yes => 1,
        Metered::No => 2,
    };
    c.insert("metered".into(), metered.to_variant());
    if let Some(w) = out.get_mut("802-11-wireless") {
        let was = read(s).is_some_and(|o| o.random_mac);
        // Leave a hand-written address alone.
        if was != p.random_mac {
            w.remove("cloned-mac-address");
            let v = if p.random_mac { "stable" } else { "permanent" };
            w.insert("assigned-mac-address".into(), v.to_variant());
        }
    }
    if read(s).is_some_and(|o| o.ipv4 != p.ipv4) {
        let ip = out.entry("ipv4".into()).or_default();
        for old in ["addresses", "address-data", "gateway", "dns", "dns-data", "routes"] {
            ip.remove(old);
        }
        let v = &p.ipv4;
        ip.insert("method".into(), if v.manual { "manual" } else { "auto" }.to_variant());
        if let Some((a, prefix)) = parse_address(&v.address).filter(|_| v.manual) {
            let one = Props::from([
                ("address".to_owned(), a.to_string().to_variant()),
                ("prefix".to_owned(), prefix.to_variant()),
            ]);
            ip.insert("address-data".into(), vec![one].to_variant());
            if let Some(g) = addr(&v.gateway) {
                ip.insert("gateway".into(), g.to_string().to_variant());
            }
        }
        if !v.dns.is_empty() {
            ip.insert("dns-data".into(), v.dns.to_variant());
            let numbers: Vec<u32> = v.dns.iter().filter_map(|d| addr(d)).map(|a| u32::from_ne_bytes(a.octets())).collect();
            ip.insert("dns".into(), numbers.to_variant());
        }
        // Own servers instead of the network's, not besides them.
        ip.insert("ignore-auto-dns".into(), (!v.manual && !v.dns.is_empty()).to_variant());
    }
    out
}

/// A new connection to a network that hides its name.
pub fn hidden(name: &str, security: super::Security, password: &str) -> Settings {
    let pairs = |v: Vec<(&str, glib::Variant)>| -> Props { v.into_iter().map(|(k, v)| (k.to_owned(), v)).collect() };
    let mut s = Settings::from([
        ("connection".to_owned(), pairs(vec![("id", name.to_variant()), ("type", "802-11-wireless".to_variant())])),
        (
            "802-11-wireless".to_owned(),
            pairs(vec![("ssid", name.as_bytes().to_vec().to_variant()), ("hidden", true.to_variant())]),
        ),
    ]);
    if security != super::Security::Open {
        s.insert("802-11-wireless-security".into(), super::secrets(security, password));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wired() -> Settings {
        let ip = Props::from([
            ("method".to_owned(), "auto".to_variant()),
            ("route-metric".to_owned(), 50i64.to_variant()),
        ]);
        let c = Props::from([("id".to_owned(), "Cable".to_variant()), ("type".to_owned(), "802-3-ethernet".to_variant())]);
        Settings::from([("connection".to_owned(), c), ("ipv4".to_owned(), ip)])
    }

    #[test]
    fn round_trip() {
        let s = wired();
        let mut p = read(&s).unwrap();
        assert!(p.autoconnect && !p.ipv4.manual && p.ipv4.dns.is_empty() && !p.has_password);
        // Nothing changed: the address part isn't touched.
        assert_eq!(write(&s, &p).get("ipv4"), s.get("ipv4"));
        p.autoconnect = false;
        p.priority = 5;
        p.metered = Metered::Yes;
        p.ipv4 = Ipv4 {
            manual: true,
            address: "10.0.0.9/16".into(),
            gateway: "10.0.0.1".into(),
            dns: split_dns("1.1.1.1, 9.9.9.9"),
        };
        let t = write(&s, &p);
        assert_eq!(read(&t).unwrap(), p);
        assert_eq!(get::<i64>(&t["ipv4"], "route-metric"), Some(50), "the rest stays");
        // Back to automatic.
        p.ipv4 = Ipv4::default();
        let u = write(&t, &p);
        assert!(!u["ipv4"].contains_key("address-data") && !u["ipv4"].contains_key("dns"));
        assert_eq!(get::<String>(&u["ipv4"], "method").as_deref(), Some("auto"));
    }

    #[test]
    fn own_dns() {
        let s = wired();
        let mut p = read(&s).unwrap();
        p.ipv4.dns = vec!["1.1.1.1".into()];
        let t = write(&s, &p);
        assert_eq!(get::<bool>(&t["ipv4"], "ignore-auto-dns"), Some(true));
        assert_eq!(get::<Vec<u32>>(&t["ipv4"], "dns"), Some(vec![u32::from_ne_bytes([1, 1, 1, 1])]));
        let mut old = t.clone();
        old.get_mut("ipv4").unwrap().remove("dns-data");
        assert_eq!(read(&old).unwrap().ipv4.dns, ["1.1.1.1"]);
    }

    #[test]
    fn complaints() {
        let ip = |a: &str, g: &str, d: &str| Ipv4 { manual: true, address: a.into(), gateway: g.into(), dns: split_dns(d) }.complain();
        assert_eq!(ip("192.168.1.20/24", "192.168.1.1", "1.1.1.1"), None);
        assert_eq!(ip("192.168.1.20", "", ""), None);
        assert!(ip("192.168.1.300/24", "", "").is_some());
        assert!(ip("192.168.1.20/40", "", "").is_some());
        assert!(ip("192.168.1.20/24", "192.168.2.1", "").is_some());
        assert!(ip("192.168.1.20/24", "192.168.1.20", "").is_some());
        assert!(ip("192.168.1.20/24", "", "dns.example").is_some());
        assert_eq!(Ipv4::default().complain(), None);
    }

    #[test]
    fn random_address() {
        let mut s = wired();
        s.insert("802-11-wireless".into(), Props::new());
        let mut p = read(&s).unwrap();
        assert!(!write(&s, &p)["802-11-wireless"].contains_key("assigned-mac-address"));
        p.random_mac = true;
        let t = write(&s, &p);
        assert!(read(&t).unwrap().random_mac);
        p.random_mac = false;
        assert!(!read(&write(&t, &p)).unwrap().random_mac);
    }
}
