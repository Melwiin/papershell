//! The X server — or a simulated one.
//!
//! With `PAPERSHELL_SCREENS=/path/screens.json` set, screens are read from that
//! file and changes are written back to it. That's how the whole feature is
//! tested without touching a real screen.

use std::path::PathBuf;
use std::process::Command;

use super::layout::{Target, differences, xrandr_args};
use super::nvidia::{self, Trouble};
use super::{Active, Setup, profiles, randr};

/// The simulated screens, if we're simulating.
pub fn simulated() -> Option<PathBuf> {
    std::env::var_os("PAPERSHELL_SCREENS").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// May screens be changed at all?
///
/// Real ones only if the owner switched live switching on: on 2026-12-02 a
/// rotation through xrandr hung the NVIDIA driver and took the session with it,
/// and once the driver hangs nothing that goes through X can undo it — the
/// watchdog included. A settings file that can't be read counts as off.
pub fn allowed() -> Result<(), String> {
    permitted(simulated().is_some(), profiles::load().is_ok_and(|f| f.live))
}

fn permitted(simulation: bool, live: bool) -> Result<(), String> {
    if simulation || live {
        return Ok(());
    }
    Err("Live switching is off, so nothing is applied. It's at the bottom of the Displays page.".into())
}

/// Is this a graphics driver that can't be trusted with every change (see
/// [`nvidia::forbidden`])? `PAPERSHELL_LIMITED` says so in a simulation.
pub fn limited() -> bool {
    match simulated() {
        Some(_) => std::env::var_os("PAPERSHELL_LIMITED").is_some(),
        None => nvidia::present(),
    }
}

/// Why `targets` can't be applied on this driver, if so.
pub fn refused(setup: &Setup, targets: &[Target]) -> Option<String> {
    nvidia::forbidden(setup, targets).filter(|_| limited())
}

pub fn read() -> Result<Setup, String> {
    match simulated() {
        Some(p) => {
            let t = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            serde_json::from_str(&t).map_err(|e| format!("{}: {e}", p.display()))
        }
        None => randr::read().map_err(|e| format!("reading the screens: {e}")),
    }
}

/// Is a fullscreen window (a game) open? Changing screens under one is asking
/// for trouble.
fn fullscreen() -> bool {
    Command::new("bspc")
        .args(["query", "-N", "-n", ".fullscreen.window"])
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.trim_ascii().is_empty())
}

/// Make the screens look like `targets`. Check them first.
pub fn execute(setup: &Setup, targets: &[Target]) -> Result<(), Trouble> {
    if differences(setup, targets).is_empty() {
        return Ok(());
    }
    allowed().map_err(Trouble::Refused)?;
    if simulated().is_none() && fullscreen() {
        return Err(Trouble::Refused("Close the fullscreen window (a game?) first.".into()));
    }
    if let Some(why) = refused(setup, targets) {
        return Err(Trouble::Refused(why));
    }
    restore(setup, targets)
}

/// The same for going back, which must work whatever has been switched off or
/// opened in the meantime.
pub fn restore(setup: &Setup, targets: &[Target]) -> Result<(), Trouble> {
    let args = xrandr_args(setup, targets);
    if args.is_empty() {
        return Ok(());
    }
    let no = |e: String| Trouble::Refused(e);
    if let Some(p) = simulated() {
        if std::env::var_os("PAPERSHELL_SCREENS_FAIL").is_some() {
            return Err(Trouble::Refused("simulated failure".into()));
        }
        if std::env::var_os("PAPERSHELL_SCREENS_STUCK").is_some() {
            return Err(Trouble::Stuck("simulated hang".into()));
        }
        let mut after = setup.clone();
        after.stale.clear();
        for (s, t) in after.screens.iter_mut().zip(targets) {
            s.primary = t.main;
            s.active =
                t.spot.map(|n| Active { mode: n.mode, x: n.x, y: n.y, rotation: n.rotation, scaled: false });
        }
        let text = serde_json::to_string_pretty(&after).map_err(|e| no(e.to_string()))?;
        let tmp = p.with_extension("tmp");
        return std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| no(e.to_string()));
    }
    // If the worst happens, at least what was saved is on the disk.
    let _ = Command::new("sync").status();
    if nvidia::present() {
        // Never xrandr here; see `allowed`.
        let meta = nvidia::metamode(setup, targets).map_err(no)?;
        nvidia::switch(&nvidia::Tools::real(), &meta)?;
        if let Some((s, _)) = setup.screens.iter().zip(targets).find(|(s, t)| t.main && !s.primary) {
            randr::set_primary(&s.connector).map_err(|e| no(format!("setting the main screen: {e}")))?;
        }
        // Only noted: whether it looks right is for the person in front of it to
        // say, and "correcting" it would be another change nobody asked for.
        std::thread::sleep(std::time::Duration::from_millis(300));
        if let Ok(after) = read() {
            let left = differences(&after, targets);
            if after.screens.len() == targets.len() && !left.is_empty() {
                eprintln!("papershell: the driver reports something else: {}", left.join("; "));
            }
        }
        return Ok(());
    }
    let out = Command::new("xrandr").args(&args).output().map_err(|e| no(format!("running xrandr: {e}")))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(no(format!("xrandr: {}", if why.is_empty() { out.status.to_string() } else { why })));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_screens_need_the_switch() {
        assert!(permitted(false, false).is_err());
        assert!(permitted(false, true).is_ok());
        assert!(permitted(true, false).is_ok());
    }
}
