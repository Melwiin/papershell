//! `papershell network …` and `papershell bluetooth …`, in the running shell.

use std::rc::Rc;

use papershell_core::bluetooth::{Device, State as Bt};
use papershell_core::network::model::{Network, Vpn, band};
use papershell_core::network::{Link, State as Net};

use crate::shell::Shell;

const NETWORK: &str = "usage: papershell network [panel | status | list | wifi on|off|toggle | connect NAME | disconnect | hotspot on|off|toggle | vpn NAME on|off]";
const BLUETOOTH: &str = "usage: papershell bluetooth [panel | status | list | on|off|toggle | connect NAME | disconnect NAME]";

fn switch(word: &str, now: bool) -> Option<bool> {
    match word {
        "on" => Some(true),
        "off" => Some(false),
        "toggle" => Some(!now),
        _ => None,
    }
}

/// By its whole name, or the only one that begins like this.
fn pick<'a, T>(all: &'a [T], name: impl Fn(&T) -> &str, wanted: &str) -> Result<&'a T, String> {
    if let Some(x) = all.iter().find(|x| name(x).eq_ignore_ascii_case(wanted)) {
        return Ok(x);
    }
    let wanted = wanted.to_lowercase();
    let mut like = all.iter().filter(|x| !wanted.is_empty() && name(x).to_lowercase().starts_with(&wanted));
    match (like.next(), like.next()) {
        (Some(x), None) => Ok(x),
        (Some(_), Some(_)) => Err(format!("\"{wanted}\" could be several")),
        _ => Err(format!("there is no \"{wanted}\" here")),
    }
}

fn link(l: Link) -> &'static str {
    match l {
        Link::Connected => "connected",
        Link::Connecting => "connecting",
        _ => "",
    }
}

fn network_status(st: &Net) -> String {
    let mut s = String::new();
    for w in st.wired.iter().filter(|w| w.link == Link::Connected) {
        s += &format!("wired     {} {}\n", w.interface, w.address.as_deref().unwrap_or(""));
    }
    match (&st.wifi, st.current()) {
        (Some(w), Some(n)) => {
            s += &format!("wifi      {} ({}) {}\n", n.name, link(w.link), w.address.as_deref().unwrap_or(""));
        }
        (Some(_), None) => s += &format!("wifi      {}\n", if st.wifi_on { "on" } else { "off" }),
        _ => {}
    }
    if let Some(h) = st.hotspot.as_ref().filter(|h| h.link != Link::Disconnected) {
        s += &format!("hotspot   {}\n", h.hotspot.name);
    }
    for v in st.vpns.iter().filter(|v| v.link != Link::Disconnected) {
        s += &format!("vpn       {} ({})\n", v.name, link(v.link));
    }
    s + &format!("internet  {:?}\n", st.connectivity).to_lowercase()
}

fn network_line(n: &Network) -> String {
    let saved = if n.saved.is_some() { "saved" } else { "" };
    format!("{:>3} % {:>7}  {:<5} {:<10} {}\n", n.strength, band(n.frequency), saved, link(n.link), n.name)
}

fn device_line(d: &Device) -> String {
    let battery = d.battery.map(|n| format!("{n} %")).unwrap_or_default();
    format!("{:<9} {:>5}  {}\n", if d.connected { "connected" } else { "" }, battery, d.name)
}

pub fn network(shell: &Rc<Shell>, args: &[&str]) -> Result<String, String> {
    if matches!(args, [] | ["panel"]) {
        shell.toggle_panel_named("network");
        return Ok(String::new());
    }
    let n = shell.network().ok_or("the network isn't available")?;
    let st = n.state();
    let wrong = || NETWORK.to_owned();
    match args {
        ["status"] => return Ok(network_status(&st)),
        ["list"] => return Ok(st.networks.iter().map(network_line).collect()),
        ["wifi", w] => n.set_wifi(switch(w, st.wifi_on).ok_or_else(wrong)?),
        ["connect", name] => {
            let x = pick(&st.networks, |x| &x.name, name)?;
            if x.saved.is_none() && x.security.needs_password() {
                return Err(format!("{} needs a password: connect in the panel (papershell network)", x.name));
            }
            n.join(&x.ssid, None);
        }
        ["disconnect"] => n.leave(),
        ["hotspot", w] => {
            let now = st.hotspot.as_ref().is_some_and(|h| h.link != Link::Disconnected);
            match (now, switch(w, now).ok_or_else(wrong)?) {
                (false, true) => n.start_hotspot(),
                (true, false) => n.leave(),
                _ => {}
            }
        }
        ["vpn", name, w] => {
            let v: &Vpn = pick(&st.vpns, |v| &v.name, name)?;
            n.set_vpn(&v.path, switch(w, v.link != Link::Disconnected).ok_or_else(wrong)?);
        }
        _ => return Err(wrong()),
    }
    Ok(String::new())
}

pub fn bluetooth(shell: &Rc<Shell>, args: &[&str]) -> Result<String, String> {
    if matches!(args, [] | ["panel"]) {
        shell.toggle_panel_named("bluetooth");
        return Ok(String::new());
    }
    let b = shell.bluetooth().ok_or("Bluetooth isn't available")?;
    let st: Bt = b.state();
    match args {
        ["status"] => {
            let s = match () {
                _ if !st.hardware => "no adapter",
                _ if !st.running => "not running",
                _ if st.on() => "on",
                _ => "off",
            };
            return Ok(format!("{s}\n"));
        }
        ["list"] => return Ok(st.devices.iter().map(device_line).collect()),
        [w @ ("on" | "off" | "toggle")] => {
            if st.adapter.is_none() {
                return Err("Bluetooth isn't running: start it in the panel (papershell bluetooth)".into());
            }
            b.set_on(switch(w, st.on()).unwrap_or(true));
        }
        ["connect", name] => b.connect_device(&pick(&st.devices, |d| &d.name, name)?.path),
        ["disconnect", name] => b.disconnect_device(&pick(&st.devices, |d| &d.name, name)?.path),
        _ => return Err(BLUETOOTH.into()),
    }
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::sample;

    #[test]
    fn picking() {
        let all = ["Headphones", "Headset", "Pad"];
        let p = |s: &str| pick(&all, |x| x, s).map(|x| *x);
        assert_eq!((p("pad"), p("headp"), p("Headset")), (Ok("Pad"), Ok("Headphones"), Ok("Headset")));
        assert!(p("head").unwrap_err().contains("several") && p("x").is_err() && p("").is_err());
    }

    #[test]
    fn switches() {
        assert_eq!([switch("on", false), switch("off", true), switch("toggle", true), switch("x", true)], [Some(true), Some(false), Some(false), None]);
    }

    #[test]
    fn texts() {
        let mut st = sample::net();
        st.wired.push(sample::cable());
        assert_eq!(network_status(&st), "wired     eth0 \nwifi      on\nvpn       Office (connected)\ninternet  unknown\n");
        assert_eq!(network_line(&st.networks[0]), " 80 %   5 GHz  saved            Home\n");
        assert_eq!(device_line(&sample::device("Phones", true, Some(7))), "connected   7 %  Phones\n");
    }
}
