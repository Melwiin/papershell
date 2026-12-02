//! Screens coming and going.
//!
//! RandR says *something* changed; we wait for things to calm down (monitors
//! flicker when they wake, and drop off the bus when they sleep), then see
//! whether a profile should be applied. Only if "Automatic" is on.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use gtk::{gio, glib};
use papershell_core::displays::layout::{differences, plan};
use papershell_core::displays::{Setup, pending, profiles, server};
use x11rb::connection::Connection;
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};

/// Something new is probably wanted soon; something gone may only be asleep.
const CAME: Duration = Duration::from_millis(1500);
const WENT: Duration = Duration::from_millis(4000);

/// What to do after looking at the screens.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Nothing,
    /// Only the workspaces follow; the screens are left alone. The sockets of
    /// screens that are plugged in but off.
    Follow { unused: Vec<String> },
    /// Apply what fits; the name if it's a set never seen before.
    Apply { new: Option<String> },
    /// A layout is being tried right now.
    Later,
}

/// Decide. Pure, for tests.
pub fn decide(setup: &Setup, file: &profiles::File, trying: bool, limited: bool) -> Verdict {
    if !file.automatic {
        return Verdict::Nothing;
    }
    if trying {
        return Verdict::Later;
    }
    if limited {
        // Nothing connected: asleep. Leave the workspaces where they are.
        if setup.screens.iter().all(|s| s.active.is_none()) {
            return Verdict::Nothing;
        }
        let off = setup.screens.iter().filter(|s| s.active.is_none());
        return Verdict::Follow { unused: off.map(|s| s.socket.clone()).collect() };
    }
    // No usable screen: they're asleep, or this is a server without any.
    let Some(p) = plan(setup, &file.profiles) else { return Verdict::Nothing };
    if !p.problems.errors.is_empty() {
        return Verdict::Nothing;
    }
    match p.fit {
        None => Verdict::Apply { new: Some(p.profile.name) },
        Some(_) if differences(setup, &p.targets).is_empty() => Verdict::Nothing,
        Some(_) => Verdict::Apply { new: None },
    }
}

/// Which monitors are plugged in, for telling "came" from "went".
fn plugged(s: &Setup) -> Vec<String> {
    s.screens.iter().map(|s| s.socket.clone()).collect()
}

pub struct Hotplug {
    /// The newest change; older ones waiting give up.
    newest: Cell<u64>,
    last: RefCell<Vec<String>>,
    /// Called when a layout was applied (with the name of a new profile).
    applied: Box<dyn Fn(Option<String>)>,
    /// Called when only the workspaces should follow.
    followed: Box<dyn Fn(Vec<String>)>,
}

thread_local! {
    static WATCHER: RefCell<Option<Rc<Hotplug>>> = const { RefCell::new(None) };
}

impl Hotplug {
    pub fn start(applied: impl Fn(Option<String>) + 'static, followed: impl Fn(Vec<String>) + 'static) {
        if server::simulated().is_some() {
            return;
        }
        let last = server::read().map(|s| plugged(&s)).unwrap_or_default();
        let h = Rc::new(Hotplug { newest: Cell::new(0), last: RefCell::new(last), applied: Box::new(applied),
            followed: Box::new(followed),
        });
        WATCHER.with(|w| *w.borrow_mut() = Some(h));
        std::thread::spawn(|| {
            if let Err(e) = listen() {
                eprintln!("papershell: not watching for screens: {e}");
            }
        });
        // Whatever happened while we weren't looking (also: we were restarted
        // in the middle of a change).
        glib::timeout_add_local_once(CAME, changed);
    }

    fn check(self: &Rc<Self>) {
        let Ok(setup) = server::read() else { return };
        *self.last.borrow_mut() = plugged(&setup);
        let file = match profiles::load() {
            Ok(f) => f,
            Err(e) => return eprintln!("papershell: displays: {e}"),
        };
        let trying = pending::load().is_some_and(|p| !p.left().is_zero());
        match decide(&setup, &file, trying, server::limited()) {
            Verdict::Nothing => {}
            Verdict::Follow { unused } => (self.followed)(unused),
            Verdict::Later => {
                glib::timeout_add_local_once(Duration::from_secs(1), changed);
            }
            Verdict::Apply { new } => {
                eprintln!("papershell: screens changed — applying {}", new.as_deref().unwrap_or("the profile that fits"));
                let weak = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let r = gio::spawn_blocking(|| crate::displays::run(&["apply".to_owned()])).await;
                    if let (Some(h), Ok(0)) = (weak.upgrade(), r) {
                        (h.applied)(new);
                    }
                });
            }
        }
    }
}

/// Something about the screens changed.
fn changed() {
    let Some(h) = WATCHER.with(|w| w.borrow().clone()) else { return };
    let mine = h.newest.get() + 1;
    h.newest.set(mine);
    let now = server::read().map(|s| plugged(&s)).unwrap_or_default();
    let went = h.last.borrow().iter().any(|s| !now.contains(s));
    glib::timeout_add_local_once(if went { WENT } else { CAME }, move || {
        if h.newest.get() == mine {
            h.check();
        }
    });
}

/// Wait for RandR events, forever (on its own thread).
fn listen() -> Result<(), Box<dyn std::error::Error>> {
    let (conn, n) = x11rb::connect(None)?;
    let root = conn.setup().roots[n].root;
    conn.randr_query_version(1, 5)?.reply()?;
    conn.randr_select_input(root, NotifyMask::SCREEN_CHANGE | NotifyMask::OUTPUT_CHANGE)?.check()?;
    conn.flush()?;
    loop {
        conn.wait_for_event()?;
        // One change comes as a dozen events.
        std::thread::sleep(Duration::from_millis(120));
        while conn.poll_for_event()?.is_some() {}
        glib::MainContext::default().invoke(changed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use papershell_core::displays::profiles::{File, Profile};
    use papershell_core::displays::{Active, Mode, Monitor, Screen};

    fn screen(connector: &str, socket: &str, x: Option<i32>) -> Screen {
        let mode = Mode::new(2560, 1440, 144.0);
        Screen {
            connector: connector.into(),
            socket: socket.into(),
            monitor: Monitor { vendor: "HKC".into(), product: 1, serial: "1".into(), name: "x".into() },
            modes: vec![mode],
            native: Some((2560, 1440)),
            primary: x == Some(2560),
            active: x.map(|x| Active { mode, x, y: 0, rotation: Default::default(), scaled: false }),
        }
    }
    fn setup(screens: Vec<Screen>) -> Setup {
        Setup { screens, stale: vec![], sockets: vec![], max_active: 4, max_size: (32767, 32767) }
    }
    fn desk() -> Setup {
        setup(vec![screen("DP-0", "a", Some(2560)), screen("DP-2", "b", Some(0))])
    }
    fn file() -> File {
        File { automatic: true, profiles: vec![Profile::from_setup("Desk", &desk())], ..File::default() }
    }

    #[test]
    fn off_means_off() {
        let f = File { automatic: false, ..file() };
        let mut one = desk();
        one.screens.pop();
        assert_eq!(decide(&one, &f, false, false), Verdict::Nothing);
    }

    #[test]
    fn known_and_right_needs_nothing() {
        assert_eq!(decide(&desk(), &file(), false, false), Verdict::Nothing);
    }

    #[test]
    fn known_but_wrong_is_put_right() {
        let mut d = desk();
        d.screens[1].active = None;
        assert_eq!(decide(&d, &file(), false, false), Verdict::Apply { new: None });
    }

    #[test]
    fn a_new_set_is_applied_and_named() {
        let mut d = desk();
        d.screens.pop();
        d.stale.push("DP-2".into());
        assert_eq!(decide(&d, &file(), false, false), Verdict::Apply { new: Some("HKC x".into()) });
    }

    #[test]
    fn all_asleep_or_trying_waits() {
        assert_eq!(decide(&setup(vec![]), &file(), false, false), Verdict::Nothing);
        let mut d = desk();
        d.screens[1].active = None;
        assert_eq!(decide(&d, &file(), true, false), Verdict::Later);
    }

    #[test]
    fn a_limited_driver_only_moves_workspaces() {
        let mut d = desk();
        d.screens.pop();
        d.stale.push("DP-2".into());
        assert_eq!(decide(&d, &file(), false, true), Verdict::Follow { unused: vec![] });
        // Plugged in but off: reported, not switched on.
        let mut d = desk();
        d.screens[1].active = None;
        assert_eq!(decide(&d, &file(), false, true), Verdict::Follow { unused: vec!["b".into()] });
        // All asleep.
        assert_eq!(decide(&setup(vec![]), &file(), false, true), Verdict::Nothing);
        let off = File { automatic: false, ..file() };
        assert_eq!(decide(&desk(), &off, false, true), Verdict::Nothing);
    }
}
