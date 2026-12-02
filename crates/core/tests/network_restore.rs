//! Taking settings back while the program ends: without a main loop. The
//! stand-in NetworkManager needs a thread of its own to answer.

#[path = "../fake/nm.rs"]
#[allow(dead_code)]
mod nm;

use std::sync::mpsc;

use gtk::glib;
use nm::{Bus, FakeNm, until};
use papershell_core::network::{Network, profile};

#[test]
fn restore_blocking() {
    let bus = Bus::start();
    let conn = bus.connect();
    let (say, hear) = mpsc::channel();
    let (stop, stopped) = mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let fake = FakeNm::start(&conn);
            say.send(fake.cable()).unwrap();
            while stopped.try_recv().is_err() {
                while ctx.iteration(false) {}
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let (updates, started) = (fake.updates.borrow().clone(), fake.started.borrow().clone());
            (updates, started)
        })
        .unwrap()
    });
    let cable = hear.recv().unwrap();
    let net = Network::start(&bus.connect());
    until("the cable", || net.saved(&cable).is_some() && net.state().used_by(&cable).is_some());
    let old = net.saved(&cable).unwrap();
    assert!(profile::read(&old).is_some());
    net.restore_blocking(&cable, old);
    stop.send(()).unwrap();
    let (updates, started) = thread.join().unwrap();
    // For good, and in use again.
    assert_eq!((updates, started), (vec![(cable.clone(), 1)], vec![cable]));
}
