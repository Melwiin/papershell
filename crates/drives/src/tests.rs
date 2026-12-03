//! Against a stand-in udisks on a private bus; nothing here needs root, or a drive.

#[path = "../../core/fake/udisks.rs"]
#[allow(dead_code, unused_imports)]
mod udisks;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gtk::glib;
use papershell_core::storage::startup::{Entry, List, Report, Result as Went, Want};
use udisks::{Bus, FakeUdisks, sample};

use super::mount::{self, Ntfs, Tools};
use super::{Files, asked_by, mount_all, set};

/// A probe that ends like this.
fn probe(dir: &std::path::Path, what: &str) -> PathBuf {
    let p = dir.join("probe");
    let _ = std::fs::remove_file(&p);
    std::fs::write(&p, format!("#!/bin/sh\n{what}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[test]
fn codes_and_people() {
    assert_eq!([0, 14, 15, 13, 19].map(|c| Ntfs::read(Some(c))), [Ntfs::Fine, Ntfs::Hibernated, Ntfs::Unclean, Ntfs::Damaged, Ntfs::Unknown]);
    assert_eq!(Ntfs::read(None), Ntfs::Unknown);
    let p = "root:x:0:0::/root:/bin/sh\nme:x:1000:1000::/home/me:/bin/sh\n";
    assert_eq!(asked_by(Some("1000".into()), p).as_deref(), Some("me"));
    assert_eq!([asked_by(Some("0".into()), p), asked_by(Some("1001".into()), p), asked_by(Some("x".into()), p), asked_by(None, p)], [None, None, None, None]);
}

/// The stand-in answers on its own thread; ours is blocked while it waits.
#[test]
fn mounting() {
    let dir = std::env::temp_dir().join(format!("papershell-drives-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bus = Bus::start();
    let conn = bus.connect();
    let d = dir.clone();
    type Job = Box<dyn FnOnce(&std::rc::Rc<FakeUdisks>) + Send>;
    let (jobs, todo) = std::sync::mpsc::channel::<Job>();
    let (ready, go) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let ctx = glib::MainContext::new();
        ctx.with_thread_default(|| {
            let f = FakeUdisks::start(&conn, &d);
            let s = sample(&f);
            ready.send([s.data, s.games, s.windows, s.root]).unwrap();
            loop {
                match todo.try_recv() {
                    Ok(job) => job(&f),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    Err(_) => {}
                }
                while ctx.iteration(false) {}
                std::thread::sleep(Duration::from_millis(1));
            }
        })
        .unwrap();
    });
    let [data, games, _windows, _root] = go.recv().unwrap();
    // Do something over there, and wait for it.
    let over = |job: Box<dyn FnOnce(&std::rc::Rc<FakeUdisks>) + Send>| {
        let (a, b) = std::sync::mpsc::channel();
        jobs.send(Box::new(move |f| {
            job(f);
            a.send(()).unwrap();
        }))
        .unwrap();
        b.recv().unwrap();
    };
    let reset = |data: String, games: String| {
        over(Box::new(move |f| {
            for p in [data, games] {
                f.unmount_quietly(&p);
                f.fixed(&p);
            }
            f.mounted.borrow_mut().clear();
        }))
    };
    let tools = |p: PathBuf| Tools { conn: bus.connect(), probe: p, appear: Duration::from_millis(300), limit: 3000 };
    let e = |uuid: &str, ro: bool| Entry { uuid: uuid.into(), name: uuid.into(), user: "me".into(), read_only: ro };
    let fine = probe(&dir, "exit 0");

    // The stand-in: sda3 is Big2 (NTFS), nvme0n1p1 Games (ext4), sdc2 Windows.
    let t = tools(fine.clone());
    let o = mount::one(&t, &e("uuid-sda3", false));
    assert_eq!((o.result, o.why.as_str()), (Went::Mounted, ""));
    assert!(o.at.ends_with("/run/media/me/Big2"));
    assert_eq!(mount::one(&t, &e("uuid-sda3", false)).result, Went::Mounted, "already there");
    assert_eq!(mount::one(&t, &e("uuid-sdc2", true)).result, Went::Mounted, "to read, as wanted");
    assert_eq!(mount::one(&t, &e("uuid-nope", false)).result, Went::Missing);
    // Never the system, whoever wrote the list.
    for (uuid, why) in [("uuid-sdd2", "part of the system"), ("uuid-sdc3", "part of the system"), ("uuid-sdd3", "part of the system")] {
        let o = mount::one(&t, &e(uuid, false));
        assert!(o.result != Went::ReadOnly && (o.result == Went::Failed && o.why.contains(why) || !o.at.is_empty()), "{uuid}: {o:?}");
    }
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let a = asked.clone();
    over(Box::new(move |f| *a.lock().unwrap() = f.users.borrow().clone()));
    assert!(asked.lock().unwrap().iter().all(|u| u == "me"), "on the user's behalf");

    // What speaks against writing: to read only, with the reason. udisks isn't asked to write.
    use papershell_core::storage::startup::Trouble;
    for (what, trouble) in [
        ("exit 14", Some(Trouble::Hibernated)),
        ("exit 15", Some(Trouble::Unclean)),
        ("exit 13", Some(Trouble::Damaged)),
        ("exit 18", None),
        ("sleep 20", None),
    ] {
        reset(data.clone(), games.clone());
        let mut t = tools(probe(&dir, what));
        t.limit = 700;
        let o = mount::one(&t, &e("uuid-sda3", false));
        assert_eq!((o.result, o.trouble), (Went::ReadOnly, trouble), "{what}");
        assert!(!o.why.is_empty());
        let how = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let h = how.clone();
        over(Box::new(move |f| *h.lock().unwrap() = f.mounted.borrow().clone()));
        assert!(how.lock().unwrap().iter().all(|(_, o)| o == "ro"), "{what}");
    }
    reset(data.clone(), games.clone());
    let o = mount::one(&tools(dir.join("no such program")), &e("uuid-sda3", false));
    assert_eq!((o.result, o.why.as_str()), (Went::ReadOnly, "Its state couldn't be checked."));

    // The kernel refuses, though the probe was happy.
    let t = tools(probe(&dir, "exit 0"));
    reset(data.clone(), games.clone());
    let p = data.clone();
    over(Box::new(move |f| f.broken(&p, "Failed", "volume is dirty and \"force\" flag is not set!")));
    let o = mount::one(&t, &e("uuid-sda3", false));
    assert_eq!((o.result, o.why.as_str(), o.trouble), (Went::ReadOnly, "It wasn't shut down cleanly.", Some(Trouble::Unclean)));
    // Not even to read.
    let p = data.clone();
    over(Box::new(move |f| f.dead(&p)));
    reset(data.clone(), games.clone());
    let p = data.clone();
    over(Box::new(move |f| f.dead(&p)));
    let o = mount::one(&t, &e("uuid-sda3", false));
    assert_eq!((o.result, o.at.as_str()), (Went::Failed, ""));

    // One hangs forever: the others are done, and it's left alone in time.
    reset(data.clone(), games.clone());
    let p = data.clone();
    over(Box::new(move |f| f.hang(&p)));
    let files = Files { list: dir.join("etc/drives.toml"), report: dir.join("run/drives.json") };
    let mut l = List::default();
    l.drives = vec![e("uuid-sda3", false), e("uuid-nvme0n1p1", false)];
    super::write(&files.list, &l.text()).unwrap();
    let mut slow = t.clone();
    slow.limit = 60_000;
    let began = Instant::now();
    let r = mount_all(&slow, &files, Duration::from_millis(1500)).unwrap();
    assert!(began.elapsed() < Duration::from_secs(4));
    assert_eq!([r.drives[0].result, r.drives[1].result], [Went::Late, Went::Mounted]);
    assert_eq!(Report::load(&files.report), r);
    assert_eq!(std::fs::metadata(&files.report).unwrap().permissions().mode() & 0o777, 0o644);
    // Nothing on the list, no list, a broken list.
    std::fs::remove_file(&files.list).unwrap();
    assert!(mount_all(&t, &files, Duration::from_secs(1)).unwrap().drives.is_empty());
    std::fs::write(&files.list, "[[drive]\n").unwrap();
    assert!(mount_all(&t, &files, Duration::from_secs(1)).is_err());
    std::fs::remove_file(&files.list).unwrap();

    // Changing the list: mounted at once, for who asked; nothing silly gets in.
    let p = data.clone();
    over(Box::new(move |f| f.unhang(&p)));
    reset(data.clone(), games.clone());
    set(&t, &files, "me", "uuid-sda3", Want::On).unwrap();
    let l = List::load(&files.list).unwrap();
    assert_eq!((l.want("uuid-sda3"), l.drives[0].user.as_str(), l.drives[0].name.as_str()), (Want::On, "me", "Big2"));
    assert_eq!(Report::load(&files.report).of("uuid-sda3").unwrap().result, Went::Mounted);
    for (uuid, want) in [("uuid-sdd2", Want::On), ("uuid-sdc2", Want::On), ("../x", Want::On), ("uuid-none", Want::ReadOnly)] {
        assert!(set(&t, &files, "me", uuid, want).is_err(), "{uuid}");
    }
    assert_eq!(List::load(&files.list).unwrap(), l);
    set(&t, &files, "me", "uuid-sda3", Want::Off).unwrap();
    assert!(List::load(&files.list).unwrap().drives.is_empty() && Report::load(&files.report).drives.is_empty());

    // ── Repairing ──
    // Programs of our own, which note what they're asked and end as they're told.
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let program = |name: &str, what: &str| {
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\necho {name} \"$@\" >> {}/ran\n{what}\n", dir.display())).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let ran = || {
        let s = std::fs::read_to_string(dir.join("ran")).unwrap_or_default();
        let _ = std::fs::remove_file(dir.join("ran"));
        s
    };
    let kit = super::Kit { bin: bin.clone() };
    let mend = |t: &Tools, uuid: &str| super::mend(&kit, t, &files, "me", uuid);
    let _ = std::fs::remove_file(&files.report);
    reset(data.clone(), games.clone());

    // Not installed: said, and mounted as before.
    let why = mend(&t, "uuid-sda3").unwrap_err();
    assert!(why.contains("ntfsprogs"), "{why}");
    assert_eq!(Report::load(&files.report).of("uuid-sda3").unwrap().result, Went::Mounted);

    // All right: looked at first, then repaired, then mounted to write.
    program("ntfsfix", "exit 0");
    mend(&t, "uuid-sda3").unwrap();
    assert_eq!(ran(), "ntfsfix --no-action /dev/sda3\nntfsfix --clear-dirty /dev/sda3\n");
    let o = Report::load(&files.report).of("uuid-sda3").cloned().unwrap();
    assert_eq!((o.result, o.why.as_str()), (Went::Mounted, ""));

    // Beyond repair: nothing is changed.
    program("ntfsfix", "exit 1");
    let why = mend(&tools(probe(&dir, "exit 13")), "uuid-sda3").unwrap_err();
    assert!(why.contains("beyond") && why.contains("chkdsk"), "{why}");
    assert_eq!(ran(), "ntfsfix --no-action /dev/sda3\n");
    assert_eq!(Report::load(&files.report).of("uuid-sda3").unwrap().result, Went::ReadOnly);

    // Hibernated, or it can't be told: ntfsfix isn't even started.
    program("ntfsfix", "exit 0");
    for (what, word) in [("exit 14", "hibernated"), ("exit 18", "checked")] {
        let why = mend(&tools(probe(&dir, what)), "uuid-sda3").unwrap_err();
        assert!(why.contains(word), "{why}");
        assert_eq!(ran(), "", "{what}");
        assert_eq!(Report::load(&files.report).of("uuid-sda3").unwrap().result, Went::ReadOnly);
    }
    // Repaired, but the probe still isn't happy.
    let why = mend(&tools(probe(&dir, "exit 15")), "uuid-sda3").unwrap_err();
    assert!(why.contains("wasn't enough"), "{why}");
    ran();

    // In use: left as it is.
    let p = data.clone();
    over(Box::new(move |f| f.broken(&format!("unmount {p}"), "DeviceBusy", "target is busy")));
    assert!(mend(&t, "uuid-sda3").unwrap_err().contains("still using"));
    assert_eq!(ran(), "");
    let p = data.clone();
    over(Box::new(move |f| f.fixed(&format!("unmount {p}"))));

    // ext4: only what's safe; damage that needs decisions is left.
    program("e2fsck", "exit 1");
    mend(&t, "uuid-nvme0n1p1").unwrap();
    assert_eq!(ran(), "e2fsck -f -p /dev/nvme0n1p1\n");
    program("e2fsck", "exit 4");
    assert!(mend(&t, "uuid-nvme0n1p1").unwrap_err().contains("decisions"));
    ran();

    // Never these.
    for uuid in ["uuid-sdd2", "uuid-sdc2", "uuid-sdc3", "uuid-none", "../x"] {
        assert!(mend(&t, uuid).is_err(), "{uuid}");
    }
    assert_eq!(ran(), "");

    drop(jobs);
    thread.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// The real programs, on image files: damaged on purpose, repaired, still whole.
#[test]
fn real_programs_on_images() {
    use std::io::{Seek, SeekFrom, Write};
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("papershell-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ok = |c: &mut Command| c.output().map(|o| o.status.code().unwrap_or(-1)).unwrap_or(-2);
    for (fs, make, check, fix, good) in [
        ("ext4", vec!["mkfs.ext4", "-q", "-F"], vec!["e2fsck", "-f", "-n"], vec!["e2fsck", "-f", "-p"], vec![0, 1]),
        ("vfat", vec!["mkfs.fat", "-F", "32"], vec!["fsck.fat", "-n"], vec!["fsck.fat", "-a", "-w"], vec![0, 1]),
        ("exfat", vec!["mkfs.exfat"], vec!["fsck.exfat", "-n"], vec!["fsck.exfat", "-p"], vec![0, 1]),
    ] {
        assert!(papershell_core::storage::startup::tool(fs).is_some_and(|(p, _)| p == fix[0]), "{fs}");
        let img = dir.join(fs);
        std::fs::File::create(&img).unwrap().set_len(64 << 20).unwrap();
        let with = |words: &[&str]| ok(Command::new(words[0]).args(&words[1..]).arg(&img));
        if with(&make) != 0 {
            eprintln!("{fs}: not installed, skipped");
            continue;
        }
        assert_eq!(with(&check), 0, "{fs}: new");
        let mut f = std::fs::OpenOptions::new().write(true).open(&img).unwrap();
        match fs {
            // "Not cleanly unmounted", and a wrong count. (The superblock has a checksum.)
            "ext4" => {
                for what in ["ssv state 0", "ssv free_blocks_count 7"] {
                    assert_eq!(ok(Command::new("debugfs").args(["-w", "-R", what]).arg(&img)), 0);
                }
            }
            // The two copies of the table differ.
            "vfat" => {
                f.seek(SeekFrom::Start(32 * 512 + 40)).unwrap();
                f.write_all(&[9, 0, 0, 0]).unwrap();
            }
            // "Dirty".
            _ => {
                f.seek(SeekFrom::Start(0x6a)).unwrap();
                f.write_all(&[2, 0]).unwrap();
            }
        }
        drop(f);
        let code = with(&fix);
        assert!(good.contains(&code), "{fs}: {code}");
        assert_eq!(with(&check), 0, "{fs}: repaired");
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The whole way for NTFS, on an image file: marked as Windows does it, noticed,
/// repaired, and the files still there. Needs ntfsprogs.
#[test]
fn ntfs_image() {
    use std::process::Command;
    let dir = std::env::temp_dir().join(format!("papershell-ntfs-image-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img = dir.join("ntfs");
    std::fs::File::create(&img).unwrap().set_len(64 << 20).unwrap();
    let path = img.to_str().unwrap().to_owned();
    let run = |words: &[&str]| Command::new(words[0]).args(&words[1..]).output().map(|o| o.status.code().unwrap_or(-1)).unwrap_or(-2);
    if run(&["mkfs.ntfs", "-F", "-Q", "-q", &path]) != 0 {
        eprintln!("ntfsprogs isn't installed, skipped");
        let _ = std::fs::remove_dir_all(dir);
        return;
    }
    let marked = || super::ntfs::marked(&path);
    let state = || Ntfs::read(Some(run(&["ntfs-3g.probe", "--readwrite", &path])));
    assert_eq!((marked(), state()), (Some(false), Ntfs::Fine), "new");
    // A file on it.
    std::fs::write(dir.join("file"), b"still here").unwrap();
    assert_eq!(run(&["ntfscp", &path, dir.join("file").to_str().unwrap(), "file"]), 0);
    let content = || Command::new("ntfscat").args([path.as_str(), "file"]).output().unwrap().stdout;
    // Windows' mark: ntfsfix alone leaves it, so that Windows checks.
    assert_eq!(run(&["ntfsfix", &path]), 0);
    assert_eq!((marked(), state()), (Some(true), Ntfs::Fine), "marked, but in order");
    // Looking changes nothing.
    let before = std::fs::read(&img).unwrap();
    assert_eq!(run(&["ntfsfix", "--no-action", &path]), 0);
    assert!(std::fs::read(&img).unwrap() == before, "--no-action changed something");
    assert_eq!(run(&["ntfsfix", "--clear-dirty", &path]), 0);
    assert_eq!((marked(), state()), (Some(false), Ntfs::Fine), "repaired");
    assert_eq!(content(), b"still here");
    // Not NTFS at all: the look says no, and nothing is done.
    std::fs::write(&img, vec![0xa5u8; 4 << 20]).unwrap();
    assert_eq!(marked(), None);
    assert!(run(&["ntfsfix", "--no-action", &path]) != 0 && state() != Ntfs::Fine);
    let _ = std::fs::remove_dir_all(dir);
}
