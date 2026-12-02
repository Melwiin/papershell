//! The Bluetooth client against a stand-in BlueZ on a private bus.

#[path = "../fake/bluez.rs"]
#[allow(dead_code)]
mod bluez;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use bluez::{Bus, FakeBluez, Manner, until};
use papershell_core::bluetooth::agent::{self, Ask, Question};
use papershell_core::bluetooth::{Bluetooth, Busy, Kind};

#[test]
fn bluetooth() {
    let bus = Bus::start();

    // No chip: nothing to see. A chip, but no service: it can be started.
    let none = Bluetooth::start_with(&bus.connect(), || false, &["true"]);
    assert!(!none.state().hardware);
    drop(none);
    let bad = Bluetooth::start_with(&bus.connect(), || true, &["false"]);
    assert!(bad.state().hardware && !bad.state().running);
    bad.start_service();
    assert!(bad.state().starting);
    until("a problem", || bad.state().problem.is_some() && !bad.state().starting);
    let dismissed = Bluetooth::start_with(&bus.connect(), || true, &["sh", "-c", "exit 126"]);
    dismissed.start_service();
    until("dismissed", || !dismissed.state().starting);
    assert_eq!(dismissed.state().problem, None);

    // Started: it's switched on, too.
    let bt = Bluetooth::start_with(&bus.connect(), || true, &["true"]);
    let st = || bt.state();
    let questions: Rc<RefCell<Vec<Rc<Question>>>> = Rc::default();
    let over = Rc::new(Cell::new(0));
    let (q, o) = (questions.clone(), over.clone());
    let _agent = agent::start(&bt, move |x| q.borrow_mut().push(x), move || o.set(o.get() + 1)).expect("agent");
    bt.start_service();
    until("the command", || !st().starting);
    let fake = FakeBluez::start(&bus.connect(), false);
    until("on", || st().running && st().on());
    until("the agent", || fake.agent.borrow().is_some());

    // Known devices; a battery appears.
    let phones = fake.device(1, "Headphones", "audio-headset", true, None, Manner::Easy);
    let pad = fake.device(2, "Controller", "input-gaming", true, None, Manner::Away);
    until("devices", || st().devices.len() == 2);
    assert_eq!(st().devices[0].name, "Controller");
    bt.connect_device(&phones);
    assert_eq!(st().device(&phones).unwrap().busy, Some(Busy::Connecting));
    until("connected", || st().device(&phones).unwrap().connected && st().device(&phones).unwrap().busy.is_none());
    fake.battery(&phones, 80);
    until("battery", || st().device(&phones).unwrap().battery == Some(80));
    assert_eq!((st().devices[0].kind, st().connected()), (Kind::Headphones, 1));
    bt.connect_device(&pad);
    until("failure", || st().failed.is_some());
    assert_eq!(st().failed.unwrap(), (pad.clone(), "Out of reach, or switched off.".to_owned()));
    bt.clear_failure();
    bt.disconnect_device(&phones);
    until("disconnected", || st().connected() == 0);

    // Looking for new ones: those without a name are left out.
    bt.search(true);
    until("searching", || st().adapter.unwrap().searching);
    let weak = fake.device(3, "Speaker", "audio-card", false, Some(-80), Manner::Easy);
    let near = fake.device(4, "Phone", "phone", false, Some(-40), Manner::Compare);
    fake.device(5, "", "", false, Some(-30), Manner::Easy);
    fake.device(6, "Gone", "", false, None, Manner::Easy);
    until("found", || st().found.len() == 2);
    assert_eq!(st().found.iter().map(|d| d.path.clone()).collect::<Vec<_>>(), [near.clone(), weak.clone()]);
    bt.search(false);
    until("not searching", || !st().adapter.unwrap().searching);

    // Without questions.
    bt.pair(&weak);
    until("paired", || st().device(&weak).is_some_and(|d| d.paired && d.trusted && d.connected));

    // Compare codes: no, then yes.
    let next = || {
        until("a question", || !questions.borrow().is_empty());
        questions.borrow_mut().remove(0)
    };
    bt.pair(&near);
    let x = next();
    assert_eq!((x.device.as_str(), &x.ask), (near.as_str(), &Ask::Confirm("123456".into())));
    x.refuse();
    until("refused", || st().failed.is_some());
    bt.pair(&near);
    assert!(st().failed.is_none());
    next().answer("");
    until("the phone", || st().device(&near).is_some_and(|d| d.connected));

    // A code to type here.
    let old = fake.device(7, "Old thing", "", false, Some(-50), Manner::Code("0000"));
    until("old", || st().device(&old).is_some());
    bt.pair(&old);
    let x = next();
    assert_eq!(x.ask, Ask::Pin);
    assert!(x.complain("").is_some() && x.complain("0000").is_none());
    x.answer("0000");
    until("the old thing", || st().device(&old).is_some_and(|d| d.paired));

    // A code to type there.
    let keys = fake.device(8, "Keys", "input-keyboard", false, Some(-50), Manner::Keyboard);
    until("keys", || st().device(&keys).is_some());
    let before = over.get();
    bt.pair(&keys);
    assert_eq!(next().ask, Ask::Show { code: "004242".into(), typed: 0 });
    until("typed", || questions.borrow().iter().any(|x| x.ask == Ask::Show { code: "004242".into(), typed: 6 }));
    until("the keyboard", || st().device(&keys).is_some_and(|d| d.paired));
    assert_eq!(over.get(), before + 1);

    // Stopped by the user: no failure.
    let slow = fake.device(9, "Slow", "", false, Some(-50), Manner::Endless);
    until("slow", || st().device(&slow).is_some());
    bt.pair(&slow);
    bt.stop(&slow);
    until("stopped", || st().device(&slow).unwrap().busy.is_none());
    assert_eq!(st().failed, None);

    // Names, trust, being found.
    bt.rename_device(&phones, "My phones");
    bt.trust(&phones, false);
    bt.rename("paper desk");
    bt.set_visible(true);
    until("the new names", || {
        let (d, a) = (st().device(&phones).cloned().unwrap(), st().adapter.unwrap());
        (d.name.as_str(), d.trusted, a.name.as_str(), a.visible) == ("My phones", false, "paper desk", true)
    });
    assert_eq!(st().device(&phones).unwrap().address, "00:00:00:00:00:01");

    bt.forget(&keys);
    until("forgotten", || st().device(&keys).is_none());

    // Off, then the service stops.
    bt.set_on(false);
    until("off", || !st().on());
    fake.disown();
    until("stopped", || !st().running && st().adapter.is_none() && st().devices.is_empty());
    assert!(st().hardware);
}
