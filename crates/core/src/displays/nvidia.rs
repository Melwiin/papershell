//! Changing screens on NVIDIA: the whole layout in one MetaMode.
//!
//! xrandr does a change in several steps and switched a screen off in between;
//! that hung the driver once. `nvidia-settings` hands the driver the complete
//! new layout instead. The compositor is stopped meanwhile, so nothing is
//! being flipped onto a screen that's changing.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::layout::{Spot, Target};
use super::{Mode, Rotation, Screen, Setup};

/// Longer than any mode change takes; after that the driver is stuck.
const PATIENCE: Duration = Duration::from_secs(20);

/// Is this the NVIDIA driver?
pub fn present() -> bool {
    Path::new("/proc/driver/nvidia/version").exists()
}

/// Why a change didn't happen.
#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// Refused; the screens are as they were (or can be put back).
    Refused(String),
    /// The driver doesn't answer any more. Asking it for anything else, going
    /// back included, only makes it worse.
    Stuck(String),
}

/// What must not be changed live, if it would be. On 2026-12-02 (driver
/// 620.73.04) a turned screen could not be turned back, and a change that
/// switched a screen off hung the driver as well. Rates, resolutions and
/// positions of the screens that are on are fine.
pub fn forbidden(setup: &Setup, targets: &[Target]) -> Option<String> {
    let pairs = || setup.screens.iter().zip(targets);
    if pairs().any(|(s, t)| {
        let now = s.active.map_or(Rotation::Normal, |a| a.rotation);
        t.spot.is_some_and(|p| p.rotation != now)
    }) {
        return Some("Rotating while running freezes the NVIDIA driver, so it's refused.".into());
    }
    if !setup.stale.is_empty() || pairs().any(|(s, t)| s.active.is_some() != t.spot.is_some()) {
        return Some("Turning screens on or off while running can freeze the NVIDIA driver, so it's refused.".into());
    }
    let dup = |t: &[Target]| {
        let on: Vec<&Spot> = t.iter().filter_map(|t| t.spot.as_ref()).collect();
        on.iter().enumerate().any(|(i, a)| on[..i].iter().any(|b| (a.x, a.y) == (b.x, b.y)))
    };
    if dup(targets) != dup(&super::layout::current(setup)) {
        return Some("Duplicating screens while running is untested on the NVIDIA driver, so it's refused.".into());
    }
    None
}

/// The driver's name for a mode, e.g. "2560x1440_144". Only if it can't mean
/// another one: 59.94 and 60 Hz would both be called "_60".
fn mode_name(s: &Screen, m: Mode) -> Result<String, String> {
    let round = |m: &Mode| (m.mhz + 500) / 1000;
    let same = |o: &&Mode| (o.width, o.height, round(o)) == (m.width, m.height, round(&m));
    match s.modes.iter().filter(same).count() {
        1 => Ok(format!("{}x{}_{}", m.width, m.height, round(&m))),
        0 => Err(format!("{} can't show {m}.", s.connector)),
        _ => Err(format!("{} has two rates close to {m}; the driver can't be told which.", s.connector)),
    }
}

fn part(s: &Screen, p: &Spot) -> Result<String, String> {
    let rotation = match p.rotation {
        Rotation::Normal => String::new(),
        r => format!(" {{Rotation={}}}", r.arg()),
    };
    Ok(format!("{}: {} +{}+{}{rotation}", s.connector, mode_name(s, p.mode)?, p.x, p.y))
}

/// The layout as a MetaMode. Screens that aren't in it are off.
pub fn metamode(setup: &Setup, targets: &[Target]) -> Result<String, String> {
    let parts: Result<Vec<String>, String> =
        setup.screens.iter().zip(targets).filter_map(|(s, t)| t.spot.map(|p| part(s, &p))).collect();
    let parts = parts?;
    if parts.is_empty() {
        return Err("Every screen would be off.".into());
    }
    Ok(parts.join(", "))
}

/// The programs involved; replaced by stand-ins in tests.
pub struct Tools {
    pub settings: PathBuf,
    pub compositor_running: Box<dyn Fn() -> bool>,
    pub stop_compositor: Box<dyn Fn()>,
    pub start_compositor: Box<dyn Fn()>,
    pub patience: Duration,
}

impl Tools {
    pub fn real() -> Tools {
        let run = |argv: &'static [&'static str]| {
            move || {
                let _ = Command::new(argv[0]).args(&argv[1..]).stdin(Stdio::null()).status();
            }
        };
        Tools {
            settings: "nvidia-settings".into(),
            compositor_running: Box::new(|| {
                Command::new("pgrep").args(["-x", "picom"]).stdout(Stdio::null()).status().is_ok_and(|s| s.success())
            }),
            stop_compositor: Box::new(run(&["pkill", "-x", "picom"])),
            start_compositor: Box::new(run(&["setsid", "-f", "picom", "-b"])),
            patience: PATIENCE,
        }
    }
}

/// Write a line that survives a hard reset (`~/.local/state/papershell/displays.log`).
pub fn trace(what: &str) {
    if super::server::simulated().is_some() || cfg!(test) {
        return;
    }
    use std::io::Write;
    let path = crate::state::path().with_file_name("displays.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} [{}] {what}", super::pending::millis(), std::process::id());
        let _ = f.sync_all();
    }
}

/// Wait for `c`, but not forever.
fn wait(c: &mut Child, patience: Duration) -> Option<std::process::ExitStatus> {
    let end = Instant::now() + patience;
    loop {
        match c.try_wait() {
            Ok(Some(s)) => return Some(s),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => return None,
        }
    }
}

/// Switch to `meta`, with the compositor out of the way.
pub fn switch(tools: &Tools, meta: &str) -> Result<(), Trouble> {
    trace(&format!("switch to {meta}"));
    let composited = (tools.compositor_running)();
    if composited {
        (tools.stop_compositor)();
        let end = Instant::now() + Duration::from_secs(3);
        while (tools.compositor_running)() {
            if Instant::now() > end {
                return Err(Trouble::Refused("picom didn't stop, so nothing was changed.".into()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // Let what it drew last reach the screens.
        std::thread::sleep(tools.patience.min(Duration::from_millis(600)));
    }
    trace("compositor is out of the way; asking the driver");
    let result = assign(tools, meta);
    trace(&format!("driver: {result:?}"));
    // Stuck: starting anything that draws would only hang as well.
    if composited && !matches!(result, Err(Trouble::Stuck(_))) {
        std::thread::sleep(tools.patience.min(Duration::from_millis(800)));
        (tools.start_compositor)();
        trace("compositor started again");
    }
    result
}

fn assign(tools: &Tools, meta: &str) -> Result<(), Trouble> {
    let mut c = Command::new(&tools.settings)
        .arg("--assign")
        .arg(format!("CurrentMetaMode={meta}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| Trouble::Refused(format!("nvidia-settings: {e}")))?;
    match wait(&mut c, tools.patience) {
        Some(s) if s.success() => Ok(()),
        Some(s) => Err(Trouble::Refused(format!("nvidia-settings refused the layout ({s})."))),
        None => {
            let _ = c.kill();
            Err(Trouble::Stuck("The graphics driver stopped answering.".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;
    use std::rc::Rc;

    use super::super::fake::*;
    use super::super::layout::{Use, current, resize, reuse};
    use super::*;

    #[test]
    fn layouts_become_metamodes() {
        let d = desk();
        let now = current(&d);
        assert_eq!(metamode(&d, &now).unwrap(), "DP-0: 2560x1440_144 +2560+0, DP-2: 2560x1440_144 +0+0");
        let mut t = now.clone();
        resize(&mut t, 1, Mode::new(2560, 1440, 120.0), Rotation::Left);
        assert_eq!(
            metamode(&d, &t).unwrap(),
            "DP-0: 2560x1440_144 +1440+0, DP-2: 2560x1440_120 +0+0 {Rotation=left}"
        );
        let only = reuse(&d, &now, &now, Use::Only(0));
        assert_eq!(metamode(&d, &only).unwrap(), "DP-0: 2560x1440_144 +0+0");
        let off = vec![Target { spot: None, main: false }; 2];
        assert!(metamode(&d, &off).is_err());
    }

    #[test]
    fn only_rates_resolutions_and_positions_are_allowed() {
        let d = desk();
        let now = current(&d);
        let mut t = now.clone();
        resize(&mut t, 1, Mode::new(1920, 1080, 60.0), Rotation::Normal);
        assert_eq!(forbidden(&d, &t), None);
        let mut swapped = now.clone();
        (swapped[0].spot.as_mut().unwrap().x, swapped[1].spot.as_mut().unwrap().x) = (0, 2560);
        assert_eq!(forbidden(&d, &swapped), None);
        // Turned, or turned back.
        resize(&mut t, 1, Mode::new(1920, 1080, 60.0), Rotation::Left);
        assert!(forbidden(&d, &t).unwrap().contains("Rotating"));
        let mut turned = d.clone();
        turned.screens[1].active.as_mut().unwrap().rotation = Rotation::Left;
        assert!(forbidden(&turned, &now).is_some());
        // Off, on, only one, a screen that dropped out, duplicates.
        let only = reuse(&d, &now, &now, Use::Only(0));
        assert!(forbidden(&d, &only).unwrap().contains("on or off"));
        let mut off = d.clone();
        off.screens[1].active = None;
        assert!(forbidden(&off, &now).is_some());
        let mut dropped = d.clone();
        dropped.screens.pop();
        dropped.stale.push("DP-2".into());
        assert!(forbidden(&dropped, &current(&dropped)).is_some());
        assert!(forbidden(&d, &reuse(&d, &now, &now, Use::Duplicate)).unwrap().contains("Duplicating"));
    }

    #[test]
    fn ambiguous_rates_are_refused() {
        let mut d = desk();
        d.screens[0].modes.push(Mode::new(2560, 1440, 143.9));
        assert!(metamode(&d, &current(&d)).unwrap_err().contains("two rates"));
    }

    /// Stand-ins that write down what happens, in order.
    fn tools(script: &str, dir: &str) -> (Tools, Rc<RefCell<Vec<String>>>, PathBuf) {
        let d = std::env::temp_dir().join(format!("ps-nv-{dir}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("nvidia-settings");
        std::fs::write(&exe, format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}/args\n{script}\n", d.display())).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let log: Rc<RefCell<Vec<String>>> = Rc::default();
        let up = Rc::new(RefCell::new(true));
        let (l1, l2, u1, u2, u3) = (log.clone(), log.clone(), up.clone(), up.clone(), up);
        let t = Tools {
            settings: exe,
            compositor_running: Box::new(move || *u1.borrow()),
            stop_compositor: Box::new(move || {
                l1.borrow_mut().push("stop".into());
                *u2.borrow_mut() = false;
            }),
            start_compositor: Box::new(move || {
                l2.borrow_mut().push("start".into());
                *u3.borrow_mut() = true;
            }),
            patience: Duration::from_millis(300),
        };
        (t, log, d)
    }

    #[test]
    fn one_call_with_the_compositor_stopped() {
        let (t, log, d) = tools("exit 0", "ok");
        assert_eq!(switch(&t, "DP-0: a +0+0"), Ok(()));
        assert_eq!(*log.borrow(), ["stop", "start"]);
        assert_eq!(std::fs::read_to_string(d.join("args")).unwrap(), "--assign CurrentMetaMode=DP-0: a +0+0\n");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn refusal_brings_the_compositor_back() {
        let (t, log, d) = tools("exit 1", "no");
        assert!(matches!(switch(&t, "x"), Err(Trouble::Refused(_))));
        assert_eq!(*log.borrow(), ["stop", "start"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_stuck_driver_is_left_alone() {
        let (t, log, d) = tools("exec sleep 30", "stuck");
        assert!(matches!(switch(&t, "x"), Err(Trouble::Stuck(_))));
        assert_eq!(*log.borrow(), ["stop"], "nothing is started on a stuck driver");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_compositor_that_stays_means_no_change() {
        let (mut t, _, d) = tools("exit 0", "stays");
        t.compositor_running = Box::new(|| true);
        assert!(matches!(switch(&t, "x"), Err(Trouble::Refused(_))));
        assert!(!d.join("args").exists(), "nothing was asked of the driver");
        let _ = std::fs::remove_dir_all(d);
    }
}
