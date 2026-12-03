//! The storage client against a stand-in udisks on a private bus.

#[path = "../fake/udisks.rs"]
#[allow(dead_code)]
mod udisks;

use papershell_core::storage::{Busy, DriveKind, Storage, System, space};
use udisks::{Bus, FakeUdisks, sample, until};

#[test]
fn storage() {
    let dir = std::env::temp_dir().join(format!("papershell-storage-{}", std::process::id()));
    let bus = Bus::start();
    let fake = FakeUdisks::start(&bus.connect(), &dir);
    let s = sample(&fake);
    let st = Storage::start_with(&bus.connect(), &fake.mountinfo(), false);
    let now = || st.state();
    until("the drives", || now().running && now().drives.len() == 5);

    // Built-in ones by name, the stick last.
    let names: Vec<_> = now().drives.iter().map(|d| d.name.clone()).collect();
    assert_eq!(names, ["Intenso SSD", "KINGSTON SA400M8240G", "Samsung SSD 980 1TB", "WDC WD10EZEX", "SanDisk Ultra"]);
    let kinds: Vec<_> = now().drives.iter().map(|d| d.kind).collect();
    assert_eq!(kinds, [DriveKind::Ssd, DriveKind::Ssd, DriveKind::Nvme, DriveKind::Hdd, DriveKind::Usb]);
    let v = |p: &str| now().volume(p).cloned().unwrap();

    // What's the system's, and what's Windows'.
    assert_eq!(v(&s.root).system, Some(System::InUse));
    assert_eq!(v(&s.root).mounts.len(), 2);
    let systems: Vec<_> = now().drives[0].volumes.iter().map(|v| (v.system, v.windows)).collect();
    assert_eq!(systems, [(Some(System::Reserved), false), (None, true), (Some(System::Boot), false)]);
    let linux: Vec<_> = now().drives[1].volumes.iter().map(|v| v.system).collect();
    assert_eq!(linux, [Some(System::Boot), Some(System::InUse), Some(System::Swap)]);
    assert!(v(&s.data).system.is_none() && !v(&s.data).windows);
    assert_eq!((v(&s.data).name(), v(&s.data).fs_name(), v(&s.windows).name()), ("Big2".into(), "NTFS".into(), "499 GB volume".into()));

    // Health: asked for, without waking anything up.
    assert!(!now().drives[2].health.known);
    st.check_health();
    until("the health", || now().drives[..4].iter().all(|d| d.health.known) && now().drives[2].health.worn == Some(7));
    let h = now().drives[3].health.clone();
    assert_eq!((h.failing, h.temperature, h.hours, h.bad_sectors), (true, Some(34), Some(10_000), Some(12)));
    assert!(!now().drives[2].health.failing && now().drives[2].health.temperature == Some(40));
    assert!(fake.checks.borrow().iter().all(|(p, nowakeup)| *nowakeup != p.ends_with("samsung")));

    // Mounting and unmounting.
    st.mount(&s.games, false);
    assert_eq!(v(&s.games).busy, Some(Busy::Mounting));
    until("mounted", || v(&s.games).mounted().is_some() && v(&s.games).busy.is_none());
    let m = v(&s.games).mounted().cloned().unwrap();
    assert!(m.at.ends_with("/run/media/me/Games") && !m.read_only && v(&s.games).system.is_none());
    fake.broken(&format!("unmount {}", s.games), "DeviceBusy", "target is busy");
    st.unmount(&s.games);
    until("busy", || now().failed.is_some());
    assert!(now().failed.unwrap().1.contains("still using"));
    fake.fixed(&format!("unmount {}", s.games));
    st.unmount(&s.games);
    until("unmounted", || v(&s.games).mounted().is_none());
    assert!(now().failed.is_none());

    // A damaged one: not at all, but to read.
    fake.broken(&s.data, "Failed", "Error mounting /dev/sda3: volume is dirty and \"force\" flag is not set!");
    st.mount(&s.data, false);
    until("failure", || now().failed.is_some());
    assert_eq!(now().failed.unwrap(), (s.data.clone(), "It wasn't shut down cleanly.".to_owned()));
    st.mount(&s.data, true);
    until("to read", || v(&s.data).mounted().is_some_and(|m| m.read_only));
    assert_eq!(fake.mounted.borrow().last().unwrap(), &(s.data.clone(), "ro".to_owned()));
    // Dismissed at the password: no failure.
    fake.broken(&s.stick, "NotAuthorizedDismissed", "");
    st.mount(&s.stick, false);
    until("dismissed", || v(&s.stick).busy.is_none());
    assert!(now().failed.is_none());

    // Pulled out.
    fake.remove(&s.stick);
    until("gone", || now().volume(&s.stick).is_none());

    // Space of something that's really there.
    let found = std::rc::Rc::new(std::cell::RefCell::new(None));
    let f = found.clone();
    gtk::glib::spawn_future_local(async move { *f.borrow_mut() = Some((space("/").await, space("/nope").await)) });
    until("space", || found.borrow().is_some());
    let (root, nope) = found.borrow_mut().take().unwrap();
    assert!(root.is_some_and(|s| s.total > 0 && (0.0..=1.0).contains(&s.used())) && nope.is_none());

    fake.disown();
    until("stopped", || !now().running && now().drives.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// Looks at the real drives, changing nothing. Prints no serial numbers.
#[test]
#[ignore = "reads the real drives"]
fn real_storage() {
    let st = Storage::start(&papershell_core::bus::system().expect("system bus"));
    until("the drives", || !st.state().drives.is_empty());
    for d in st.state().drives {
        println!("{} · {} · {} · {:?}", d.name, d.kind.name(), papershell_core::storage::model::size(d.size), d.health);
        for v in d.volumes {
            println!("   {:10} {:12} {:8} {:>7} system {:?} windows {} mounted {}", v.device, v.label, v.fs_name(), papershell_core::storage::model::size(v.size), v.system, v.windows, v.mounts.len());
        }
    }
}
