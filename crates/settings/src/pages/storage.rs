//! Storage: the drives, what's on them, and how they are.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gtk::{glib, prelude::*};
use papershell_core::config::Change;
use papershell_core::storage::model::size;
use papershell_core::storage::startup::{self, List, Outcome, Report, Trouble, Want};
use papershell_core::storage::{self, Busy, Drive, Health, Space, State, Storage, Volume};

use super::Page;
use crate::app::App;
use crate::live::Live;
use crate::widgets::{button, choices, mono, row, section, segmented, text, toggle};

/// Cells of the line that shows how full a volume is.
const CELLS: usize = 40;
const REFRESH: u32 = 10;

#[derive(Default)]
pub struct Model {
    storage: OnceCell<Option<Rc<Storage>>>,
    live: Rc<Live>,
    space: RefCell<HashMap<String, Space>>,
    show_system: Cell<bool>,
    watching: Cell<bool>,
    /// Counts changes of the list, so the switches show what really is.
    changes: Cell<u32>,
    /// Being changed.
    changing: RefCell<Option<String>>,
    repair: RefCell<Repair>,
    /// Drives the page was built for.
    built: RefCell<Vec<String>>,
}

impl Model {
    #[cfg(test)]
    pub fn refresh_for_test(&self) {
        self.live.refresh();
    }

    fn state(&self) -> State {
        self.storage.get().and_then(|s| s.as_ref()).map(|s| s.state()).unwrap_or_default()
    }

    fn storage(&self, app: &Rc<App>) -> Option<Rc<Storage>> {
        self.storage
            .get_or_init(|| {
                let conn = papershell_core::bus::system().inspect_err(|e| app.complain(&e.to_string())).ok()?;
                let s = Storage::start(&conn);
                let weak = Rc::downgrade(app);
                s.connect(move |st| {
                    let Some(a) = weak.upgrade() else { return };
                    let m = &a.storage;
                    // A drive came or went: other sections.
                    let drives: Vec<String> = st.drives.iter().map(|d| d.path.clone()).collect();
                    if a.page() == Page::Storage && *m.built.borrow() != drives {
                        // (Health, for the first time or for a new one.)
                        if let Some(Some(s)) = m.storage.get() {
                            s.check_health();
                        }
                        a.rebuild();
                    }
                    measure(&a, st);
                    m.live.refresh();
                });
                Some(s)
            })
            .clone()
    }
}

/// Ask how full the mounted volumes are.
fn measure(app: &Rc<App>, st: &State) {
    for v in st.volumes() {
        let Some(at) = v.mounted().map(|m| m.at.clone()) else { continue };
        let weak = Rc::downgrade(app);
        glib::spawn_future_local(async move {
            let Some(s) = storage::space(&at).await else { return };
            let Some(a) = weak.upgrade() else { return };
            if a.storage.space.borrow_mut().insert(at, s) != Some(s) {
                a.storage.live.refresh();
            }
        });
    }
}

/// Again and again while the page is shown.
fn watch(app: &Rc<App>) {
    if app.storage.watching.replace(true) {
        return;
    }
    let weak = Rc::downgrade(app);
    glib::timeout_add_seconds_local(REFRESH, move || {
        let Some(a) = weak.upgrade() else { return glib::ControlFlow::Break };
        if a.page() != Page::Storage {
            a.storage.watching.set(false);
            return glib::ControlFlow::Break;
        }
        measure(&a, &a.storage.state());
        // The files about mounting at startup may be new.
        a.storage.live.refresh();
        glib::ControlFlow::Continue
    });
}

fn act(app: &Rc<App>, f: impl Fn(&Rc<App>, &Rc<Storage>) + 'static) -> impl Fn() + 'static {
    let weak = Rc::downgrade(app);
    move || {
        let Some(a) = weak.upgrade() else { return };
        if let Some(s) = a.storage.storage(&a) {
            f(&a, &s);
        }
        a.storage.live.refresh();
    }
}

pub fn build(app: &Rc<App>) -> Vec<gtk::Box> {
    let m = &app.storage;
    let Some(s) = m.storage(app) else {
        return vec![section("STORAGE", &[row("No system bus", "The drives can't be reached.", &text("", "set-desc"))])];
    };
    let st = m.state();
    if m.built.replace(st.drives.iter().map(|d| d.path.clone()).collect()).is_empty() && !st.drives.is_empty() {
        s.check_health();
    }
    watch(app);
    measure(app, &st);
    if st.drives.is_empty() {
        let t = if st.running { "No drives" } else { "Looking for drives…" };
        return vec![section("STORAGE", &[row(t, "Through udisks, which has to be installed.", &text("", "set-desc"))])];
    }
    let mut out: Vec<gtk::Box> = st
        .drives
        .iter()
        .map(|d| {
            let path = d.path.clone();
            let part = |key: fn(&Model, &Drive, &State) -> String, fill: fn(&Rc<App>, &Drive, &State, &gtk::Box)| {
                let (w1, w2): (Weak<App>, Weak<App>) = (Rc::downgrade(app), Rc::downgrade(app));
                let (p1, p2) = (path.clone(), path.clone());
                let find = |a: &App, p: &str| {
                    let st = a.storage.state();
                    st.drives.iter().find(|d| d.path == p).cloned().map(|d| (d, st))
                };
                m.live.slot(
                    move || w1.upgrade().and_then(|a| find(&a, &p1).map(|(d, st)| key(&a.storage, &d, &st))).unwrap_or_default(),
                    move |b| {
                        let Some(a) = w2.upgrade() else { return };
                        if let Some((d, st)) = find(&a, &p2) {
                            fill(&a, &d, &st, b);
                        }
                    },
                )
            };
            section(
                &d.name.to_uppercase(),
                &[
                    part(|_, d, _| format!("{:?} {:?} {}", d.kind, d.health, d.size), about),
                    part(
                        |m, d, st| {
                            let space: Vec<_> = d.volumes.iter().map(|v| v.mounted().and_then(|x| m.space.borrow().get(&x.at).copied())).collect();
                            let shown: Vec<_> = space.iter().map(|s| s.map(|s| (s.total, size(s.free)))).collect();
                            let (list, report) = (List::load(&startup::list_path()), Report::load(&startup::report_path()));
                            let at_start: Vec<_> = d.volumes.iter().map(|v| (list.as_ref().map(|l| l.want(&v.uuid)), report.of(&v.uuid), startup::missing(&v.fs))).collect();
                            format!(
                                "{:?} {:?} {} {shown:?} {at_start:?} {} {} {:?} {:?}",
                                d.volumes,
                                st.failed,
                                m.show_system.get(),
                                startup::helper_path().exists(),
                                m.changes.get(),
                                m.changing.borrow(),
                                m.repair.borrow()
                            )
                        },
                        volumes,
                    ),
                ],
            )
        })
        .collect();
    let weak = Rc::downgrade(app);
    let t = toggle(m.show_system.get(), move |v| {
        if let Some(a) = weak.upgrade() {
            a.storage.show_system.set(v);
            a.storage.live.refresh();
        }
    });
    if !startup::helper_path().exists() {
        out.push(section(
            "MOUNT AT STARTUP",
            &[row(
                "Has to be set up once",
                "In a terminal, in papershell's folder: sudo storage/install. Then each drive gets a switch here.",
                &text("", "set-desc"),
            )],
        ));
    }
    let weak = Rc::downgrade(app);
    let notify = toggle(app.store.get().storage.notify, move |v| {
        if let Some(a) = weak.upgrade() {
            a.save(&[Change::bool("storage", "notify", v)]);
        }
    });
    out.push(section(
        "NOTIFICATIONS",
        &[row("Trouble at startup", "A drive is read-only, missing, or wasn't mounted.", &notify)],
    ));
    out.push(section(
        "THIS PAGE",
        &[row("Show system partitions", "What Linux and Windows need to start and run. Nothing can be changed there.", &t)],
    ));
    out
}

fn used_for(hours: u64) -> String {
    match hours {
        0..48 => format!("{hours} hours of use"),
        48..8766 => format!("{} days of use", hours / 24),
        _ => format!("{:.1} years of use", hours as f64 / 8766.0),
    }
}

/// How the drive is, in words.
fn condition(h: &Health) -> String {
    let mut v = Vec::new();
    if h.failing {
        v.push("It reports that it's failing. Copy what matters to another drive".to_owned());
    }
    if let Some(n) = h.bad_sectors.filter(|n| *n > 0) {
        v.push(format!("{n} bad sectors"));
    }
    if let Some(n) = h.worn {
        v.push(format!("{n} % worn"));
    }
    if let Some(t) = h.temperature {
        v.push(format!("{t} °C"));
    }
    if let Some(n) = h.hours {
        v.push(used_for(n));
    }
    v.join(" · ")
}

fn about(_: &Rc<App>, d: &Drive, _: &State, b: &gtk::Box) {
    let state = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("status-dot");
    dot.set_valign(gtk::Align::Center);
    let (word, class) = match () {
        _ if d.health.failing => ("FAILING", Some("off")),
        _ if d.health.known => ("HEALTHY", None),
        _ => ("HEALTH UNKNOWN", Some("none")),
    };
    if let Some(c) = class {
        dot.add_css_class(c);
    }
    let l = mono(word);
    l.add_css_class("section-title");
    if d.health.failing {
        l.add_css_class("warn");
    }
    state.append(&dot);
    state.append(&l);
    let mut words = vec![condition(&d.health)];
    if !d.volumes.is_empty() && d.volumes.iter().all(|v| v.system.is_some()) {
        words.push("Only system partitions".into());
    }
    words.retain(|w| !w.is_empty());
    b.append(&row(&format!("{} · {}", d.kind.name(), size(d.size)), &words.join(" · "), &state));
}

fn volumes(app: &Rc<App>, d: &Drive, st: &State, b: &gtk::Box) {
    let all = app.storage.show_system.get();
    for v in d.volumes.iter().filter(|v| all || v.system.is_none()) {
        b.append(&volume(app, v, st));
        if v.system.is_none() && startup::uuid_ok(&v.uuid) && startup::helper_path().exists() {
            if let Some(r) = repair(app, v, st) {
                b.append(&r);
            }
        }
        if v.system.is_none() && v.mountable && startup::uuid_ok(&v.uuid) && startup::helper_path().exists() {
            b.append(&at_startup(app, v));
        }
    }
}

/// Off, to read only, or on.
fn at_startup(app: &Rc<App>, v: &Volume) -> gtk::Widget {
    let list = List::load(&startup::list_path());
    let want = list.as_ref().map(|l| l.want(&v.uuid)).unwrap_or(Want::Off);
    let report = Report::load(&startup::report_path());
    let about = match (&list, report.of(&v.uuid)) {
        (Err(_), _) => "The list of drives can't be read.".to_owned(),
        (Ok(_), _) if want == Want::Off && v.windows => "Windows' own partition is only mounted to read.".into(),
        (Ok(_), Some(o)) if want != Want::Off => said(o),
        _ if want == Want::Off => String::new(),
        _ => "From the next start on.".into(),
    };
    let mut options = vec![("off", "OFF"), ("ro", "READ-ONLY")];
    if !v.windows {
        options.push(("rw", "ON"));
    }
    let (weak, uuid) = (Rc::downgrade(app), v.uuid.clone());
    let pick = segmented(&choices(&options), want.word(), move |w| {
        if let (Some(a), Some(w)) = (weak.upgrade(), Want::parse(w)) {
            choose(&a, &uuid, w);
        }
    });
    pick.set_sensitive(list.is_ok() && app.storage.changing.borrow().is_none());
    let r = row("Mount at startup", &about, &pick);
    r.add_css_class("set-sub");
    r
}

/// How the last start went, in words.
fn said(o: &Outcome) -> String {
    use startup::Result as Went;
    match o.result {
        Went::Mounted => "Mounted at the last start.".into(),
        Went::ReadOnly => format!("Only to read: {}", lower(&o.why)),
        Went::Failed => format!("Didn't work: {}", lower(&o.why)),
        Went::Missing => "It wasn't connected at the last start.".into(),
        Went::Late => "It took too long at the last start and was left alone.".into(),
    }
}

/// For the middle of a sentence; names keep their capitals.
fn lower(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if !s.starts_with("Windows") => f.to_lowercase().chain(c).collect(),
        _ => s.to_owned(),
    }
}

fn choose(app: &Rc<App>, uuid: &str, want: Want) {
    let m = &app.storage;
    *m.changing.borrow_mut() = Some(uuid.to_owned());
    m.live.refresh();
    helper(app, &["set", uuid, want.word()], |a, r| {
        a.storage.changing.take();
        if let Err(Some(why)) = r {
            a.complain(&format!("That couldn't be changed: {why}"));
        }
    });
}

/// Run the helper as root. The error: why not; nothing if the password was dismissed.
fn helper(app: &Rc<App>, args: &[&str], done: impl FnOnce(&Rc<App>, Result<(), Option<String>>) + 'static) {
    // (Tests bring their own, which needs no password.)
    let mut argv: Vec<std::ffi::OsString> = match std::env::var_os("PAPERSHELL_DRIVES") {
        Some(_) => Vec::new(),
        None => vec!["pkexec".into()],
    };
    argv.push(startup::helper_path().into());
    argv.extend(args.iter().map(std::ffi::OsString::from));
    let weak = Rc::downgrade(app);
    glib::spawn_future_local(async move {
        let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
        let flags = gtk::gio::SubprocessFlags::STDERR_PIPE | gtk::gio::SubprocessFlags::STDOUT_SILENCE;
        let (code, text) = match gtk::gio::Subprocess::newv(&argv, flags) {
            Ok(p) => {
                let err = p.communicate_utf8_future(None).await.ok().and_then(|(_, e)| e).unwrap_or_default();
                (if p.has_exited() { p.exit_status() } else { -1 }, err.to_string())
            }
            Err(e) => (-1, e.to_string()),
        };
        let Some(a) = weak.upgrade() else { return };
        // The last line says it; 126: dismissed at the password.
        let why = text.trim().lines().last().unwrap_or("").trim_start_matches("papershell-drives: ").to_owned();
        let r = match code {
            0 => Ok(()),
            126 => Err(None),
            _ if why.is_empty() => Err(Some("no permission".into())),
            // It doesn't know what it's asked for.
            _ if why.starts_with("usage:") => {
                Err(Some("The helper is an older version. In a terminal, in papershell's folder: sudo storage/install".into()))
            }
            _ => Err(Some(why)),
        };
        done(&a, r);
        a.storage.changes.set(a.storage.changes.get() + 1);
        a.storage.live.refresh();
    });
}

// ───────────────────────────── Repair ─────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
enum Repair {
    #[default]
    None,
    Asking(String),
    Running(String),
    Done(String, Result<(), String>),
}

impl Repair {
    fn uuid(&self) -> Option<&str> {
        match self {
            Repair::None => None,
            Repair::Asking(u) | Repair::Running(u) | Repair::Done(u, _) => Some(u),
        }
    }
}

/// What's wrong with a volume, as far as it's known.
fn trouble(v: &Volume, st: &State) -> Option<(Trouble, String)> {
    // Written to: can't be too bad.
    if v.mounted().is_some_and(|m| !m.read_only) {
        return None;
    }
    let tried = st.failed.as_ref().filter(|(p, _)| *p == v.path).map(|(_, why)| why.clone());
    if let Some(o) = Report::load(&startup::report_path()).of(&v.uuid) {
        if let Some(t) = o.trouble {
            return Some((t, o.why.clone()));
        }
    }
    let why = tried?;
    match () {
        _ if why.contains("hibernated") => Some((Trouble::Hibernated, why)),
        _ if why.contains("cleanly") => Some((Trouble::Unclean, why)),
        _ if why.contains("damaged") => Some((Trouble::Damaged, why)),
        _ => None,
    }
}

/// The rows about what's wrong, and what can be done.
fn repair(app: &Rc<App>, v: &Volume, st: &State) -> Option<gtk::Widget> {
    let m = &app.storage;
    let now = m.repair.borrow().clone();
    let mine = now.uuid() == Some(v.uuid.as_str());
    let set = |r: Repair| act(app, move |a, _| *a.storage.repair.borrow_mut() = r.clone());
    let quiet = || text("", "set-desc").upcast::<gtk::Widget>();
    let (title, about, right): (String, String, gtk::Widget) = match &now {
        Repair::Running(_) if mine => (
            "Repairing…".into(),
            "It's unmounted meanwhile. Don't switch the computer off.".into(),
            quiet(),
        ),
        Repair::Done(_, Ok(())) if mine => (
            "Repaired".into(),
            "It can be written again.".into(),
            button("OK", "btn-outline", set(Repair::None)).upcast(),
        ),
        Repair::Done(_, Err(why)) if mine => (
            "Not repaired".into(),
            why.clone(),
            button("OK", "btn-outline", set(Repair::None)).upcast(),
        ),
        _ => {
            let (t, why) = trouble(v, st)?;
            if t == Trouble::Hibernated {
                ("Windows is hibernated".into(), "Start Windows and shut it down completely: hold Shift while choosing Shut down.".into(), quiet())
            } else if v.windows {
                ("Needs a check".into(), format!("{why} It's Windows' own partition: check it there, with chkdsk and /f."), quiet())
            } else if startup::tool(&v.fs).is_none() {
                ("Needs a repair".into(), format!("{why} {} can't be repaired here.", v.fs_name()), quiet())
            } else if let Some(package) = startup::missing(&v.fs) {
                ("Needs a repair".into(), format!("{why} Repairing needs {package}. In a terminal: sudo pacman -S {package}"), quiet())
            } else if mine && matches!(now, Repair::Asking(_)) {
                let go = {
                    let uuid = v.uuid.clone();
                    act(app, move |a, _| start_repair(a, &uuid))
                };
                let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                b.append(&button("CANCEL", "btn-outline", set(Repair::None)));
                b.append(&button("REPAIR", "btn-solid", go));
                (format!("Repair {}?", v.name()), t.warning(&v.fs).into(), b.upcast())
            } else {
                let ask = button("REPAIR", "btn-outline", set(Repair::Asking(v.uuid.clone())));
                // One at a time.
                ask.set_sensitive(!matches!(now, Repair::Running(_)));
                ("Needs a repair".into(), why, ask.upcast())
            }
        }
    };
    let r = row(&title, &about, &right);
    r.add_css_class("set-sub");
    Some(r)
}

fn start_repair(app: &Rc<App>, uuid: &str) {
    *app.storage.repair.borrow_mut() = Repair::Running(uuid.to_owned());
    let id = uuid.to_owned();
    helper(app, &["repair", uuid], move |a, r| {
        *a.storage.repair.borrow_mut() = match r {
            Ok(()) => Repair::Done(id, Ok(())),
            Err(None) => Repair::None,
            Err(Some(why)) => Repair::Done(id, Err(why)),
        };
        if let Some(Some(s)) = a.storage.storage.get() {
            s.clear_failure();
        }
    });
}

fn describe(v: &Volume) -> String {
    let mut x = vec![v.fs_name(), size(v.size)];
    if v.label.is_empty() && !v.fs.is_empty() {
        x.pop();
    }
    if let Some(s) = v.system {
        x.push(s.name().to_owned());
    }
    if v.windows {
        x.push("Probably Windows".into());
    }
    match (v.busy, v.mounted()) {
        (Some(Busy::Mounting), _) => x.push("Mounting…".into()),
        (Some(Busy::Unmounting), _) => x.push("Unmounting…".into()),
        (None, Some(m)) => {
            x.push(m.at.clone());
            if m.read_only {
                x.push("read-only".into());
            }
        }
        (None, None) if v.encrypted => x.push("not supported yet".into()),
        (None, None) if v.system.is_none() && v.mountable => x.push("Not mounted".into()),
        _ => {}
    }
    x.join(" · ")
}

fn volume(app: &Rc<App>, v: &Volume, st: &State) -> gtk::Widget {
    let failed = st.failed.as_ref().filter(|(p, _)| *p == v.path).map(|(_, w)| w.clone());
    let right = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    right.set_valign(gtk::Align::Center);
    let p = v.path.clone();
    match (v.busy.is_some(), v.mounted(), v.system.is_none() && v.mountable) {
        (_, _, false) => {}
        (true, _, _) => {
            let x = button("PLEASE WAIT", "btn-outline", || {});
            x.set_sensitive(false);
            right.append(&x);
        }
        (false, Some(m), _) => {
            let at = m.at.clone();
            right.append(&button("OPEN", "btn-outline", act(app, move |a, _| a.open_path(std::path::Path::new(&at)))));
            right.append(&button("UNMOUNT", "btn-outline", act(app, move |_, s| s.unmount(&p))));
        }
        (false, None, _) => {
            // Reading can't break anything: for Windows, and when mounting failed.
            if v.windows || failed.is_some() {
                let p = p.clone();
                right.append(&button("READ-ONLY", "btn-outline", act(app, move |_, s| s.mount(&p, true))));
            }
            let label = if failed.is_some() { "TRY AGAIN" } else { "MOUNT" };
            right.append(&button(label, "btn-outline", act(app, move |_, s| s.mount(&p, false))));
        }
    }
    let r = row(&v.name(), &describe(v), &right);
    let space = v.mounted().and_then(|m| app.storage.space.borrow().get(&m.at).copied());
    if failed.is_none() && space.is_none() {
        return r;
    }
    let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
    all.append(&r);
    let more = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    more.add_css_class("set-more");
    if let Some(why) = failed {
        more.append(&text(&why, "set-error"));
    } else if let Some(s) = space {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        line.add_css_class("set-bars");
        line.set_hexpand(true);
        line.set_valign(gtk::Align::Center);
        // Something on it is at least one cell.
        let full = (s.used() * CELLS as f64).round().max(if s.free < s.total { 1.0 } else { 0.0 }) as usize;
        for i in 0..CELLS {
            let c = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            c.add_css_class("meter-cell");
            c.set_hexpand(true);
            if i < full {
                c.add_css_class("on");
            }
            line.append(&c);
        }
        more.append(&line);
        let l = mono(&format!("{} FREE OF {}", size(s.free), size(s.total)).to_uppercase());
        l.add_css_class("section-title");
        l.set_xalign(1.0);
        more.append(&l);
    }
    all.append(&more);
    all.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcomes() {
        let o = |result, why: &str| Outcome {
            uuid: String::new(),
            name: String::new(),
            result,
            why: why.into(),
            at: String::new(),
            trouble: None,
        };
        use startup::Result as Went;
        assert_eq!(said(&o(Went::ReadOnly, "It wasn't shut down cleanly.")), "Only to read: it wasn't shut down cleanly.");
        assert_eq!(said(&o(Went::Failed, "Windows is hibernated. x")), "Didn't work: Windows is hibernated. x");
    }

    #[test]
    fn conditions() {
        assert_eq!([used_for(5), used_for(1686), used_for(35_253)], ["5 hours of use", "70 days of use", "4.0 years of use"]);
        let h = Health { known: true, temperature: Some(30), hours: Some(1686), bad_sectors: Some(0), worn: Some(7), ..Health::default() };
        assert_eq!(condition(&h), "7 % worn · 30 °C · 70 days of use");
        let bad = Health { failing: true, bad_sectors: Some(3), ..h };
        assert!(condition(&bad).starts_with("It reports") && condition(&bad).contains("3 bad sectors"));
        assert_eq!(condition(&Health::default()), "");
    }
}
