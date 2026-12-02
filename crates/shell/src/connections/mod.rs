//! What network and Bluetooth have in common outside their panels: notifications,
//! the launcher's entries and the commands.

pub mod alerts;
pub mod cli;

use papershell_core::bluetooth::State as Bt;
use papershell_core::network::{Link, Security, State as Net};

use crate::launcher::model::{Item, ShellCmd};
use crate::launcher::sources::cmd;

const WIFI: &str = "\u{f1eb}";
const BLUETOOTH: &str = "\u{f294}";
const HOTSPOT: &str = "\u{f0003}";
const VPN: &str = "\u{f0582}";

/// The launcher's entries.
pub fn commands(net: Option<&Net>, bt: Option<&Bt>) -> Vec<Item> {
    let mut v = Vec::new();
    if let Some(st) = net.filter(|s| s.running) {
        v.push(
            cmd("Network", "network-panel", WIFI, "wifi wi-fi wireless internet ethernet connection vpn hotspot", ShellCmd::NetworkPanel)
                .subtitle("Open the network panel"),
        );
        if st.wifi.is_some() && !st.wifi_blocked {
            let (title, on) = if st.wifi_on { ("Turn Wi-Fi off", false) } else { ("Turn Wi-Fi on", true) };
            v.push(cmd(title, "wifi", WIFI, "wifi wi-fi wireless radio", ShellCmd::Wifi(on)));
        }
        // Known ones in range: no password needed.
        let known = st.networks.iter().filter(|n| n.link == Link::Disconnected);
        for n in known.filter(|n| n.saved.is_some() || n.security == Security::Open) {
            v.push(
                cmd(&format!("Connect to {}", n.name), &format!("wifi-{}", n.name), WIFI, "wifi wi-fi network join", ShellCmd::Join(n.ssid.clone()))
                    .subtitle(if n.saved.is_some() { "Saved network" } else { "Open network" }),
            );
        }
        if st.wifi.is_some() && st.wifi_on {
            let on = st.hotspot.as_ref().is_none_or(|h| h.link == Link::Disconnected);
            let title = if on { "Start the hotspot" } else { "Stop the hotspot" };
            v.push(cmd(title, "hotspot", HOTSPOT, "wifi share tethering access point", ShellCmd::Hotspot(on)));
        }
        for x in &st.vpns {
            let on = x.link == Link::Disconnected;
            let title = format!("{} VPN {}", if on { "Connect" } else { "Disconnect" }, x.name);
            v.push(cmd(&title, &format!("vpn-{}", x.name), VPN, "vpn tunnel private", ShellCmd::Vpn(x.path.clone(), on)));
        }
    }
    if let Some(st) = bt.filter(|s| s.hardware) {
        v.push(
            cmd("Bluetooth", "bluetooth-panel", BLUETOOTH, "wireless devices pair headphones", ShellCmd::BluetoothPanel)
                .subtitle("Open the Bluetooth panel"),
        );
        if st.adapter.is_some() {
            let on = !st.on();
            let title = if on { "Turn Bluetooth on" } else { "Turn Bluetooth off" };
            v.push(cmd(title, "bluetooth", BLUETOOTH, "wireless radio", ShellCmd::Bluetooth(on)));
        }
        for d in st.devices.iter().filter(|d| st.on() && d.busy.is_none()) {
            let on = !d.connected;
            let title = format!("{} {}", if on { "Connect" } else { "Disconnect" }, d.name);
            let mut c = cmd(&title, &format!("bt-{}", d.address), crate::bluetooth::glyph(d.kind), "bluetooth device headphones", ShellCmd::Device(d.path.clone(), on));
            if let Some(n) = d.battery.filter(|_| d.connected) {
                c = c.subtitle(format!("Battery {n} %"));
            }
            v.push(c);
        }
    }
    v
}

#[cfg(test)]
pub mod sample {
    //! Made-up states.
    use papershell_core::bluetooth::{Adapter, Device, Kind, State as Bt};
    use papershell_core::network::model::{Network, Vpn, Wifi, Wired};
    use papershell_core::network::{Link, Security, State as Net};

    pub fn cable() -> Wired {
        Wired {
            path: "/cable".into(),
            interface: "eth0".into(),
            link: Link::Connected,
            speed: 1000,
            address: None,
            name: None,
            connection: None,
        }
    }

    pub fn net() -> Net {
        let n = |name: &str, security, saved: bool| Network {
            ssid: name.into(),
            name: name.into(),
            strength: 80,
            frequency: 5180,
            security,
            access_point: String::new(),
            saved: saved.then(|| "/saved".into()),
            link: Link::Disconnected,
        };
        Net {
            running: true,
            wifi_on: true,
            wifi: Some(Wifi {
                path: "/wifi".into(),
                interface: "wlan0".into(),
                link: Link::Disconnected,
                bitrate: 0,
                address: None,
                active: None,
                last_scan: 0,
            }),
            networks: vec![n("Home", Security::Psk, true), n("Cafe", Security::Open, false), n("Other", Security::Psk, false)],
            vpns: vec![Vpn {
                path: "/vpn".into(),
                name: "Office".into(),
                link: Link::Connected,
                active: None,
                wireguard: false,
                autoconnect: false,
            }],
            ..Net::default()
        }
    }

    pub fn device(name: &str, connected: bool, battery: Option<u8>) -> Device {
        Device {
            path: format!("/{name}"),
            address: "00:00".into(),
            name: name.into(),
            kind: Kind::Headphones,
            paired: true,
            trusted: true,
            connected,
            battery,
            signal: None,
            busy: None,
        }
    }

    pub fn bt(devices: Vec<Device>) -> Bt {
        Bt {
            hardware: true,
            running: true,
            adapter: Some(Adapter { path: "/hci0".into(), name: "desk".into(), on: true, searching: false, visible: false }),
            devices,
            ..Bt::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use papershell_core::bluetooth::State as Bt;

    fn titles(v: &[Item]) -> Vec<&str> {
        v.iter().map(|i| i.title.as_str()).collect()
    }

    #[test]
    fn entries() {
        let bt = sample::bt(vec![sample::device("Phones", true, Some(40)), sample::device("Pad", false, None)]);
        let v = commands(Some(&sample::net()), Some(&bt));
        assert_eq!(
            titles(&v),
            [
                "Network", "Turn Wi-Fi off", "Connect to Home", "Connect to Cafe", "Start the hotspot",
                "Disconnect VPN Office", "Bluetooth", "Turn Bluetooth off", "Disconnect Phones", "Connect Pad",
            ]
        );
        assert_eq!(v[8].subtitle, "Battery 40 %");
        // Service not running: only the panel, which starts it.
        let off = Bt { hardware: true, ..Bt::default() };
        assert_eq!(titles(&commands(None, Some(&off))), ["Bluetooth"]);
        assert!(commands(None, None).is_empty());
    }
}
