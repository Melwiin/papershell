//! Mounting one drive, so that nothing can go wrong: look first, and when in doubt
//! only read. Never repairs, never forces, never waits long.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use gtk::gio;
use gtk::glib::{self, prelude::*};
use papershell_core::bus::{self, Props};
use papershell_core::storage::model::{self, Besides, FILESYSTEM, ROOT, UDISKS, Volume};
use papershell_core::storage::startup::{Entry, Outcome, Result as Went, Trouble};

use crate::ntfs;

#[derive(Clone)]
pub struct Tools {
    pub conn: gio::DBusConnection,
    /// Tells whether an NTFS volume may be written, without writing.
    pub probe: PathBuf,
    /// How long a drive may take to appear.
    pub appear: Duration,
    /// How long udisks may take, in milliseconds.
    pub limit: i32,
}

pub fn call(t: &Tools, path: &str, iface: &str, method: &str, args: Option<glib::Variant>) -> Result<glib::Variant, glib::Error> {
    let flags = gio::DBusCallFlags::NONE;
    t.conn.call_sync(Some(UDISKS), path, iface, method, args.as_ref(), None, flags, t.limit, gio::Cancellable::NONE)
}

/// All volumes, as udisks has them now.
pub fn volumes(t: &Tools) -> Result<Vec<Volume>, String> {
    let r = call(t, ROOT, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", None).map_err(|e| bus::message(&e))?;
    let st = model::read(&bus::tree(&r.child_value(0)), &Besides::default(), true);
    Ok(st.volumes().cloned().collect())
}

pub enum Found {
    One(Box<Volume>),
    None,
    /// A copy of a drive has the same id. Which one is meant?
    Several,
}

pub fn find(all: &[Volume], uuid: &str) -> Found {
    let mut here = all.iter().filter(|v| v.uuid == uuid);
    match (here.next(), here.next()) {
        (None, _) => Found::None,
        (Some(v), None) => Found::One(Box::new(v.clone())),
        _ => Found::Several,
    }
}

/// Why a volume isn't for us.
pub fn refuse(v: &Volume) -> Option<&'static str> {
    match () {
        _ if v.system.is_some() => Some("It's part of the system."),
        _ if v.encrypted => Some("Encrypted drives aren't supported yet."),
        _ if !v.mountable => Some("There's no file system on it."),
        _ => None,
    }
}

/// What speaks against writing to an NTFS volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ntfs {
    Fine,
    Hibernated,
    Unclean,
    Damaged,
    Unknown,
}

impl Ntfs {
    /// The probe's exit code.
    pub fn read(code: Option<i32>) -> Ntfs {
        match code {
            Some(0) => Ntfs::Fine,
            Some(14) => Ntfs::Hibernated,
            Some(15) => Ntfs::Unclean,
            Some(12 | 13) => Ntfs::Damaged,
            _ => Ntfs::Unknown,
        }
    }

    pub fn trouble(self) -> Option<Trouble> {
        match self {
            Ntfs::Hibernated => Some(Trouble::Hibernated),
            Ntfs::Unclean => Some(Trouble::Unclean),
            Ntfs::Damaged => Some(Trouble::Damaged),
            Ntfs::Fine | Ntfs::Unknown => None,
        }
    }

    pub fn why(self) -> &'static str {
        match self {
            Ntfs::Fine => "",
            Ntfs::Hibernated => "Windows is hibernated. Start Windows and shut it down completely.",
            Ntfs::Unclean => "It wasn't shut down cleanly.",
            Ntfs::Damaged => "Its file system is damaged.",
            Ntfs::Unknown => "Its state couldn't be checked.",
        }
    }
}

/// With a time limit: a failing disk can take minutes to answer.
pub fn probe(t: &Tools, device: &str) -> Ntfs {
    let child = Command::new(&t.probe)
        .args(["--readwrite", device])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return Ntfs::Unknown };
    let end = Instant::now() + Duration::from_millis(t.limit as u64);
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return Ntfs::read(s.code()),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                // It may not die while the disk hangs; it's left behind then.
                let _ = child.kill();
                return Ntfs::Unknown;
            }
        }
    }
}

fn udisks_mount(t: &Tools, v: &Volume, user: &str, read_only: bool) -> Result<String, String> {
    let mut o = Props::from([
        ("as-user".to_owned(), user.to_variant()),
        ("auth.no_user_interaction".to_owned(), true.to_variant()),
    ]);
    if read_only {
        o.insert("options".into(), "ro".to_variant());
    }
    match call(t, &v.path, FILESYSTEM, "Mount", Some((o,).to_variant())) {
        Ok(r) => Ok(r.child_value(0).str().unwrap_or_default().to_owned()),
        Err(e) => {
            let name = gio::DBusError::remote_error(&e).map(|s| s.to_string()).unwrap_or_default();
            eprintln!("papershell-drives: {}: {}", v.device, bus::message(&e));
            if e.matches(gio::IOErrorEnum::TimedOut) {
                return Err("The drive didn't answer in time.".into());
            }
            Err(model::explain(&name, &bus::message(&e)).unwrap_or_else(|| "That didn't work.".into()))
        }
    }
}

pub fn one(t: &Tools, e: &Entry) -> Outcome {
    let mut o = Outcome {
        uuid: e.uuid.clone(),
        name: e.name.clone(),
        result: Went::Failed,
        why: String::new(),
        at: String::new(),
        trouble: None,
    };
    // Wait for it to appear, but not for long.
    let end = Instant::now() + t.appear;
    let v = loop {
        let found = volumes(t).map(|all| find(&all, &e.uuid));
        match found {
            Ok(Found::One(v)) => break *v,
            Ok(Found::Several) => {
                o.why = "Two drives have the same id, so it's unclear which one is meant.".into();
                return o;
            }
            _ if Instant::now() < end => std::thread::sleep(Duration::from_millis(400)),
            Ok(Found::None) => {
                o.result = Went::Missing;
                o.why = "The drive isn't connected.".into();
                return o;
            }
            Err(why) => {
                o.why = why;
                return o;
            }
        }
    };
    if let Some(m) = v.mounted() {
        (o.result, o.at) = (Went::Mounted, m.at.clone());
        return o;
    }
    if let Some(why) = refuse(&v) {
        o.why = why.into();
        return o;
    }

    let mut only_read = e.read_only;
    if !only_read && v.fs == "ntfs" {
        let state = probe(t, &v.device);
        if state != Ntfs::Fine {
            only_read = true;
            o.why = state.why().into();
            o.trouble = state.trouble();
        } else if ntfs::marked(&v.device) == Some(true) {
            // The kernel would refuse to write.
            only_read = true;
            o.why = "Windows marked it for a check.".into();
            o.trouble = Some(Trouble::Marked);
        }
    }
    let doubted = only_read && !e.read_only;
    let mut r = udisks_mount(t, &v, &e.user, only_read);
    if let (Err(why), false) = (&r, only_read) {
        // Reading may still work.
        o.why = why.clone();
        o.trouble = match () {
            _ if why.contains("cleanly") => Some(Trouble::Unclean),
            _ if why.contains("damaged") => Some(Trouble::Damaged),
            _ => None,
        };
        r = udisks_mount(t, &v, &e.user, true);
        if r.is_ok() {
            (o.result, o.at) = (Went::ReadOnly, r.unwrap_or_default());
            return o;
        }
    }
    match r {
        Ok(at) => (o.result, o.at) = (if doubted { Went::ReadOnly } else { Went::Mounted }, at),
        Err(why) => {
            o.result = Went::Failed;
            if o.why.is_empty() {
                o.why = why;
            }
        }
    }
    o
}

/// All at once. Whoever isn't done in time is left alone.
pub fn all(t: &Tools, list: &[Entry], patience: Duration) -> Vec<Outcome> {
    let (say, hear) = std::sync::mpsc::channel();
    for e in list.iter().cloned() {
        let (t, say) = (t.clone(), say.clone());
        std::thread::spawn(move || {
            let _ = say.send(one(&t, &e));
        });
    }
    drop(say);
    let end = Instant::now() + patience;
    let mut done: Vec<Outcome> = Vec::new();
    while let Ok(o) = hear.recv_timeout(end.saturating_duration_since(Instant::now())) {
        done.push(o);
    }
    // In the list's order, with those that are missing.
    list.iter()
        .map(|e| {
            done.iter().find(|o| o.uuid == e.uuid).cloned().unwrap_or_else(|| Outcome {
                uuid: e.uuid.clone(),
                name: e.name.clone(),
                result: Went::Late,
                why: "It took too long and was left alone.".into(),
                at: String::new(),
                trouble: None,
            })
        })
        .collect()
}
