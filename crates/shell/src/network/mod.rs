//! The network in the bar: a cell, and a panel to connect with.

mod panel;
#[cfg(test)]
mod ui_test;

use std::rc::Rc;

use gtk::{gdk, prelude::*};
use papershell_core::icon::Icon;
use papershell_core::network::{Connectivity, Link, Network, State};

use crate::parts::set_class;
pub use panel::{Callbacks, NetworkPanel};

const WIRED: &str = "\u{f0200}";
const HOTSPOT: &str = "\u{f0003}";
const VPN: &str = "\u{f0582}";
const WIFI_OFF: &str = "\u{f092d}";
/// Weak to strong.
const WIFI: [&str; 5] = ["\u{f092f}", "\u{f091f}", "\u{f0922}", "\u{f0925}", "\u{f0928}"];

/// What the cell shows, and how to say it.
fn glyph(st: &State) -> (&'static str, String) {
    if let Some(h) = st.hotspot.as_ref().filter(|h| h.link == Link::Connected) {
        return (HOTSPOT, format!("Network: hotspot {}", h.hotspot.name));
    }
    if let Some(w) = st.cable() {
        return (WIRED, format!("Network: wired, {}", speed(w.speed * 1000)));
    }
    match (&st.wifi, st.current()) {
        (Some(w), Some(n)) if w.link == Link::Connected => (WIFI[n.bars() as usize], format!("Network: {}", n.name)),
        (Some(_), Some(n)) => (WIFI[0], format!("Network: connecting to {}", n.name)),
        (Some(_), None) if st.wifi_on && !st.wifi_blocked => (WIFI[0], "Network: not connected".into()),
        (Some(_), None) => (WIFI_OFF, "Network: Wi-Fi is off".into()),
        (None, _) => (WIRED, "Network: not connected".into()),
    }
}

fn connected(st: &State) -> bool {
    st.cable().is_some() || st.wifi.as_ref().is_some_and(|w| w.link == Link::Connected)
}

/// Connected, but not all the way.
fn trouble(st: &State) -> Option<&'static str> {
    match st.connectivity {
        _ if !connected(st) => None,
        Connectivity::Portal => Some("This network wants you to sign in first."),
        Connectivity::Limited | Connectivity::None => Some("Connected, but there's no internet."),
        _ => None,
    }
}

/// From kbit/s: "866 Mbit/s", "2.5 Gbit/s".
fn speed(kbit: u32) -> String {
    match kbit {
        0 => String::new(),
        1..1_000_000 => format!("{} Mbit/s", (kbit + 500) / 1000),
        _ => format!("{} Gbit/s", (kbit / 100_000) as f64 / 10.0),
    }
}

/// The bar cell. Click: panel, right click: Wi-Fi on and off.
pub fn cell(net: &Rc<Network>, shown: impl Fn() -> bool + 'static, on_click: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("cell");
    b.add_css_class("status");
    b.set_cursor_from_name(Some("pointer"));
    let h = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = Icon::new("", 17);
    let alert = gtk::Label::new(Some("!"));
    alert.add_css_class("label-mono");
    alert.add_css_class("bell-count");
    alert.set_valign(gtk::Align::Center);
    h.append(&icon);
    h.append(&alert);
    b.set_child(Some(&h));
    b.connect_clicked(on_click);

    let right = gtk::GestureClick::new();
    right.set_button(gdk::BUTTON_SECONDARY);
    let n = Rc::downgrade(net);
    right.connect_released(move |_, _, _, _| {
        if let Some(n) = n.upgrade().filter(|n| n.state().wifi.is_some()) {
            n.set_wifi(!n.state().wifi_on);
        }
    });
    b.add_controller(right);

    let (b2, icon, alert) = (b.downgrade(), icon.downgrade(), alert.downgrade());
    net.connect(move |st| {
        let (Some(b), Some(icon), Some(alert)) = (b2.upgrade(), icon.upgrade(), alert.upgrade()) else { return };
        let (glyph, label) = glyph(st);
        icon.set(glyph);
        b.update_property(&[gtk::accessible::Property::Label(&label)]);
        alert.set_visible(trouble(st).is_some());
        set_class(&b, "on", connected(st));
        b.set_visible(shown() && (st.wifi.is_some() || !st.wired.is_empty()));
    });
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use papershell_core::network::model::{OwnNetwork, Wifi, Wired};

    #[test]
    fn speeds() {
        assert_eq!([866_700, 1_000_000, 2_500_000].map(speed), ["867 Mbit/s", "1 Gbit/s", "2.5 Gbit/s"]);
        assert_eq!(speed(0), "");
    }

    #[test]
    fn cell_icons() {
        let wifi = |link| Wifi {
            path: String::new(),
            interface: "wlan0".into(),
            link,
            bitrate: 0,
            address: None,
            active: None,
            last_scan: 0,
        };
        let mut st = State { running: true, wifi: Some(wifi(Link::Unavailable)), ..State::default() };
        assert_eq!(glyph(&st).0, WIFI_OFF);
        let own = papershell_core::network::hotspot::Hotspot { name: "desk".into(), fast: false };
        st.hotspot = Some(OwnNetwork { path: String::new(), hotspot: own, link: Link::Connected });
        assert_eq!(glyph(&st).0, HOTSPOT);
        st.hotspot = None;
        st.wifi_on = true;
        assert_eq!(glyph(&st).0, WIFI[0]);
        st.wired.push(Wired {
            path: String::new(),
            interface: "eth0".into(),
            link: Link::Connected,
            speed: 1000,
            address: None,
            name: None,
            connection: None,
        });
        assert_eq!(glyph(&st).0, WIRED);
        assert_eq!(trouble(&st), None);
        st.connectivity = Connectivity::Limited;
        assert!(trouble(&st).is_some());
        st.wired.clear();
        assert_eq!(trouble(&st), None); // not connected at all isn't trouble
    }
}
