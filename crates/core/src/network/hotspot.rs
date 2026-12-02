//! A Wi-Fi network of our own, sharing the other connection.

use std::io::Read;

use gtk::glib::prelude::*;

use super::model::{Settings, ssid_of};
use crate::bus::{Props, get};

#[derive(Clone, Debug, PartialEq)]
pub struct Hotspot {
    pub name: String,
    /// 5 GHz instead of 2.4 GHz.
    pub fast: bool,
}

pub fn is(s: &Settings) -> bool {
    s.get("802-11-wireless").and_then(|w| get::<String>(w, "mode")).as_deref() == Some("ap")
}

pub fn read(s: &Settings) -> Option<Hotspot> {
    if !is(s) {
        return None;
    }
    let band = s.get("802-11-wireless").and_then(|w| get::<String>(w, "band"));
    Some(Hotspot { name: super::model::name(&ssid_of(s)?), fast: band.as_deref() == Some("a") })
}

/// What's wrong with it.
pub fn complain(name: &str, password: &str) -> Option<&'static str> {
    match name.len() {
        0 => Some("Enter a name."),
        33.. => Some("The name has at most 32 characters."),
        _ => super::Security::Psk.complain(password),
    }
}

/// `old` with these changes (everything, if there's none). Without a password the old one stays.
pub fn write(old: Option<&Settings>, h: &Hotspot, password: Option<&str>) -> Settings {
    let mut s = old.cloned().unwrap_or_default();
    let mut set = |section: &str, pairs: Vec<(&str, gtk::glib::Variant)>| {
        let p: &mut Props = s.entry(section.to_owned()).or_default();
        p.extend(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)));
    };
    set("connection", vec![
        ("id", "Hotspot".to_variant()),
        ("type", "802-11-wireless".to_variant()),
        ("autoconnect", false.to_variant()),
    ]);
    set("802-11-wireless", vec![
        ("ssid", h.name.as_bytes().to_vec().to_variant()),
        ("mode", "ap".to_variant()),
        ("band", if h.fast { "a" } else { "bg" }.to_variant()),
    ]);
    set("802-11-wireless-security", vec![
        ("key-mgmt", "wpa-psk".to_variant()),
        // WPA2 with AES only.
        ("proto", vec!["rsn"].to_variant()),
        ("pairwise", vec!["ccmp"].to_variant()),
        ("group", vec!["ccmp"].to_variant()),
    ]);
    if let Some(p) = password {
        set("802-11-wireless-security", vec![("psk", p.to_variant())]);
    }
    set("ipv4", vec![("method", "shared".to_variant())]);
    set("ipv6", vec![("method", "ignore".to_variant())]);
    s
}

/// Easy to read out: no letters that look alike.
pub fn new_password() -> String {
    const LETTERS: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz123456789";
    let mut bytes = [0u8; 12];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).expect("random numbers");
    bytes.iter().map(|b| LETTERS[(b % 32) as usize] as char).collect()
}

pub fn default_name() -> String {
    gtk::glib::host_name().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let h = Hotspot { name: "desk".into(), fast: false };
        let s = write(None, &h, Some("paper and ink"));
        assert_eq!(read(&s), Some(h));
        // Changing the band keeps the rest, and doesn't touch the password.
        let mut known = s.clone();
        known.get_mut("802-11-wireless-security").unwrap().remove("psk");
        known.get_mut("connection").unwrap().insert("uuid".into(), "x".to_variant());
        let t = write(Some(&known), &Hotspot { name: "desk".into(), fast: true }, None);
        assert!(read(&t).unwrap().fast && !t["802-11-wireless-security"].contains_key("psk"));
        assert!(t["connection"].contains_key("uuid"));
        assert_eq!(read(&Settings::new()), None);
    }

    #[test]
    fn passwords() {
        let (a, b) = (new_password(), new_password());
        assert!(a != b && complain("x", &a).is_none());
        assert!(complain("", &a).is_some() && complain("x", "short").is_some() && complain(&"x".repeat(33), &a).is_some());
    }
}
