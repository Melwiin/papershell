//! The network client against a stand-in NetworkManager on a private bus.

#[path = "../fake/nm.rs"]
#[allow(dead_code)]
mod nm;

use std::cell::RefCell;
use std::rc::Rc;

use nm::{Bus, FakeNm, until};
use papershell_core::network::agent::{self, Request};
use papershell_core::network::{Link, Network, Security, hotspot, profile};

// One test, so everything shares one main loop.
#[test]
fn network() {
    let bus = Bus::start();
    let fake = FakeNm::start(&bus.connect());
    let net = Network::start(&bus.connect());
    let st = || net.state();
    until("the first state", || st().running && st().wifi.is_some());

    // The cable.
    let cable = st().cable().cloned().expect("cable");
    assert_eq!((cable.speed, cable.address.as_deref()), (1000, Some("192.168.1.20")));
    assert_eq!(cable.name.as_deref(), Some("Wired connection 1"));

    // Networks appear; access points of the same one are merged, strongest first.
    fake.access_point(1, "Home", 60, 2412, 0x188);
    let strong = fake.access_point(2, "Home", 90, 5180, 0x588);
    fake.access_point(3, "Cafe", 95, 2437, 0);
    fake.access_point(4, "Office", 80, 5200, 0x288);
    fake.access_point(5, "", 99, 5200, 0x188);
    let old = fake.remember("Attic", Some("long ago"));
    fake.access_point(6, "Attic", 20, 2412, 0x188);
    until("networks", || st().networks.len() == 4 && st().network(b"Attic").unwrap().saved.is_some());
    let names: Vec<String> = st().networks.iter().map(|n| n.name.clone()).collect();
    assert_eq!(names, ["Attic", "Cafe", "Home", "Office"]); // saved first, then equally strong by name
    let home = st().network(b"Home").cloned().unwrap();
    assert_eq!((home.strength, home.frequency, home.access_point), (90, 5180, strong));
    assert_eq!(home.security, Security::Psk);
    assert_eq!(st().network(b"Office").unwrap().security, Security::Enterprise);
    fake.set("/org/freedesktop/NetworkManager/AccessPoint/3", "org.freedesktop.NetworkManager.AccessPoint", vec![(
        "Strength",
        gtk::prelude::ToVariant::to_variant(&10u8),
    )]);
    until("a weaker signal", || st().network(b"Cafe").unwrap().bars() == 1);

    net.scan();
    until("a scan", || st().wifi.unwrap().last_scan == 1);

    // Open.
    net.join(b"Cafe", None);
    until("connecting", || st().network(b"Cafe").unwrap().link == Link::Connecting);
    until("connected", || st().network(b"Cafe").unwrap().link == Link::Connected);
    until("an address", || st().wifi.unwrap().address.as_deref() == Some("192.168.1.77"));
    assert_eq!(st().networks[0].name, "Cafe");
    until("saved", || st().network(b"Cafe").unwrap().saved.is_some());
    net.leave();
    until("disconnected", || st().wifi.unwrap().link == Link::Disconnected && st().current().is_none());

    // Right password at once.
    fake.password("Home", "correct horse");
    net.join(b"Home", Some("correct horse"));
    until("Home", || st().network(b"Home").unwrap().link == Link::Connected);
    let path = st().network(b"Home").unwrap().saved.clone().expect("saved");
    net.forget(&path);
    until("forgotten", || st().network(b"Home").unwrap().saved.is_none() && st().current().is_none());

    // Wrong, and nobody to ask: the failure is told, the profile isn't kept.
    net.join(b"Home", Some("wrong horse"));
    until("failure", || st().failed.is_some());
    let (who, why) = st().failed.unwrap();
    assert_eq!((who.as_slice(), why.as_str()), (&b"Home"[..], "The password doesn't work."));
    until("no leftovers", || fake.saved.borrow().len() == 2 && st().network(b"Home").unwrap().saved.is_none());
    net.clear_failure();
    assert!(st().failed.is_none());

    // Wrong, then asked again.
    let asked: Rc<RefCell<Vec<Rc<Request>>>> = Rc::default();
    let a = asked.clone();
    let agent = agent::start(&net, move |r| a.borrow_mut().push(r), |_| {}).expect("agent");
    until("the agent", || {
        net.join(b"Home", Some("wrong horse"));
        until("asking or failing", || !asked.borrow().is_empty() || st().failed.is_some());
        !asked.borrow().is_empty()
    });
    let r = asked.borrow_mut().pop().unwrap();
    assert_eq!((r.ssid.as_slice(), r.again), (&b"Home"[..], true));
    r.answer("still wrong");
    until("asked once more", || !asked.borrow().is_empty());
    let r = asked.borrow_mut().pop().unwrap();
    r.answer("correct horse");
    until("in", || st().network(b"Home").unwrap().link == Link::Connected);
    assert!(st().failed.is_none());

    // A saved network whose password changed, and the user gives up.
    fake.password("Attic", "new lock");
    net.join(b"Attic", None);
    until("asked", || !asked.borrow().is_empty());
    asked.borrow_mut().pop().unwrap().cancel();
    until("given up", || st().failed.is_some());
    assert!(fake.saved.borrow().contains_key(&old), "a known network stays known");
    // Another password from the start replaces the saved one.
    net.join(b"Attic", Some("new lock"));
    until("Attic", || st().network(b"Attic").unwrap().link == Link::Connected);
    assert!(asked.borrow().is_empty());

    // Change a saved one; the password stays.
    let path = st().network(b"Attic").unwrap().saved.clone().unwrap();
    let mut p = profile::read(&net.saved(&path).unwrap()).unwrap();
    assert!(p.autoconnect && p.has_password);
    p.autoconnect = false;
    let s = profile::write(&net.saved(&path).unwrap(), &p);
    let done = Rc::new(RefCell::new(None));
    let (n, d) = (net.clone(), done.clone());
    gtk::glib::spawn_future_local(async move {
        let a = n.change(&path, s, true).await;
        let b = n.password(&path).await;
        *d.borrow_mut() = Some((a, b));
    });
    until("the change", || done.borrow().is_some());
    assert_eq!(done.borrow_mut().take(), Some((Ok(()), Ok("new lock".to_owned()))));
    until("told", || st().saved.iter().any(|s| s.name == "Attic" && !s.autoconnect));

    // The cable's own connection.
    let cable = fake.cable();
    until("the cable", || st().used_by(&cable).is_some());

    // One that hides its name.
    fake.password("Cellar", "down there");
    net.join_hidden("Cellar", Security::Psk, "down there");
    until("Cellar", || st().saved.iter().any(|s| s.name == "Cellar") && st().wifi.unwrap().link == Link::Connected);
    net.leave();
    until("left", || st().wifi.unwrap().link == Link::Disconnected);

    // Our own network: made up the first time, then the same again.
    assert!(st().hotspot.is_none());
    net.start_hotspot();
    until("the hotspot", || st().hotspot.is_some_and(|h| h.link == Link::Connected));
    let h = st().hotspot.unwrap();
    let psk = || papershell_core::bus::get::<String>(&fake.saved.borrow()[&h.path]["802-11-wireless-security"], "psk").unwrap();
    let first = psk();
    assert!(hotspot::complain(&h.hotspot.name, &first).is_none());
    net.leave();
    until("closed", || st().hotspot.unwrap().link == Link::Disconnected);
    net.start_hotspot();
    until("again", || st().hotspot.unwrap().link == Link::Connected);
    assert_eq!(st().saved.iter().filter(|c| c.hotspot).count(), 1);
    let done = Rc::new(RefCell::new(None));
    let (n, d) = (net.clone(), done.clone());
    gtk::glib::spawn_future_local(async move {
        let h = hotspot::Hotspot { name: "paper".into(), fast: true };
        *d.borrow_mut() = Some(n.set_hotspot(&h, None).await);
    });
    until("the change", || done.borrow().is_some() && st().hotspot.is_some_and(|h| h.hotspot.name == "paper" && h.hotspot.fast));
    assert_eq!((done.borrow_mut().take(), psk()), (Some(Ok(())), first));
    until("anew", || st().hotspot.unwrap().link == Link::Connected);
    net.leave();
    until("closed", || st().hotspot.unwrap().link == Link::Disconnected);
    assert_eq!(st().failed, None);

    // VPNs.
    assert!(st().vpns.is_empty());
    let (good, bad) = (fake.vpn("Office", false), fake.vpn("Club", true));
    until("the VPNs", || st().vpns.len() == 2);
    let vpn = |p: &str| st().vpns.iter().find(|v| v.path == p).cloned().unwrap();
    net.set_vpn(&good, true);
    until("connecting", || vpn(&good).link == Link::Connecting);
    until("connected", || vpn(&good).link == Link::Connected);
    net.set_vpn(&good, false);
    until("off", || vpn(&good).link == Link::Disconnected);
    assert_eq!(st().vpn_failed, None);
    net.set_vpn(&bad, true);
    until("failure", || st().vpn_failed.is_some());
    assert_eq!(st().vpn_failed.unwrap(), (bad.clone(), "Its password isn't stored in NetworkManager.".to_owned()));
    net.clear_failure();

    // Radio off and on.
    net.set_wifi(false);
    until("off", || !st().wifi_on && st().wifi.unwrap().link == Link::Unavailable);
    net.set_wifi(true);
    until("on", || st().wifi_on && st().wifi.unwrap().link == Link::Disconnected);

    // Nobody but NetworkManager may ask.
    let other = bus.connect();
    let name = net.conn().unique_name().unwrap();
    let denied = Rc::new(RefCell::new(None));
    let d = denied.clone();
    let args = (
        papershell_core::network::model::Settings::new(),
        papershell_core::bus::path("/"),
        "802-11-wireless-security",
        Vec::<String>::new(),
        5u32,
    );
    other.call(
        Some(name.as_str()),
        "/org/freedesktop/NetworkManager/SecretAgent",
        "org.freedesktop.NetworkManager.SecretAgent",
        "GetSecrets",
        Some(&gtk::prelude::ToVariant::to_variant(&args)),
        None,
        gtk::gio::DBusCallFlags::NONE,
        3000,
        gtk::gio::Cancellable::NONE,
        move |r| *d.borrow_mut() = Some(r.is_err()),
    );
    until("denied", || *denied.borrow() == Some(true));
    assert!(asked.borrow().is_empty());
    drop(agent);

    // NetworkManager goes away.
    fake.disown();
    until("gone", || !st().running && st().networks.is_empty() && st().wired.is_empty());
}

/// Looks at the real network, changing nothing. Prints no names or addresses.
#[test]
#[ignore = "reads the real network"]
fn real_network() {
    let net = Network::start(&papershell_core::bus::system().expect("system bus"));
    until("the state", || net.state().running && !net.state().wired.is_empty());
    until("saved connections", || !net.state().saved.is_empty());
    let st = net.state();
    println!("connectivity {:?}, Wi-Fi on {}, blocked {}", st.connectivity, st.wifi_on, st.wifi_blocked);
    for w in &st.wired {
        println!("wired {:?}, {} Mbit/s, address {}", w.link, w.speed, w.address.is_some());
    }
    println!("Wi-Fi {:?}", st.wifi.as_ref().map(|w| (w.link, w.last_scan)));
    for n in &st.networks {
        println!("  {:3} % {:>7} {:?} saved {}", n.strength, papershell_core::network::model::band(n.frequency), n.security, n.saved.is_some());
    }
    println!("{} saved", st.saved.len());
}
