//! The X server — or a simulated one.
//!
//! With `PAPERSHELL_SCREENS=/path/screens.json` set, screens are read from that
//! file and changes are written back to it. That's how the whole feature is
//! tested without touching a real screen.

use std::path::PathBuf;
use std::process::Command;

use super::layout::{Target, xrandr_args};
use super::{Active, Setup, randr};

/// The simulated screens, if we're simulating.
pub fn simulated() -> Option<PathBuf> {
    std::env::var_os("PAPERSHELL_SCREENS").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Real screens are not changed for now: on 2026-12-02 a rotation through
/// xrandr hung the NVIDIA driver's display engine and took the session with it.
/// xrandr makes a change in several steps (it switched one screen off first),
/// and once the driver hangs nothing that goes through X can undo it — the
/// watchdog included.
const LOCKED: Option<&str> =
    Some("Changing real screens is locked for now: it hung the NVIDIA driver. Nothing is applied.");

/// May screens be changed at all?
pub fn allowed() -> Result<(), String> {
    permitted(simulated().is_some())
}

fn permitted(simulation: bool) -> Result<(), String> {
    match (simulation, LOCKED) {
        (false, Some(why)) => Err(why.to_owned()),
        _ => Ok(()),
    }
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

/// Make the screens look like `targets`. Check them first.
pub fn execute(setup: &Setup, targets: &[Target]) -> Result<(), String> {
    let args = xrandr_args(setup, targets);
    if args.is_empty() {
        return Ok(());
    }
    allowed()?;
    if let Some(p) = simulated() {
        if std::env::var_os("PAPERSHELL_SCREENS_FAIL").is_some() {
            return Err("simulated failure".into());
        }
        let mut after = setup.clone();
        after.stale.clear();
        for (s, t) in after.screens.iter_mut().zip(targets) {
            s.primary = t.main;
            s.active =
                t.spot.map(|n| Active { mode: n.mode, x: n.x, y: n.y, rotation: n.rotation, scaled: false });
        }
        let text = serde_json::to_string_pretty(&after).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("tmp");
        return std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| e.to_string());
    }
    let out = Command::new("xrandr").args(&args).output().map_err(|e| format!("running xrandr: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(format!("xrandr: {}", if why.is_empty() { out.status.to_string() } else { why }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_screens_are_locked_and_simulated_ones_are_not() {
        assert!(permitted(false).is_err());
        assert!(permitted(true).is_ok());
    }
}
